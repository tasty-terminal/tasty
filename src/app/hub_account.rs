//! 이 컴퓨터의 Tasty Hub 로그인을 앱에서 하나만 든다. 설정 창은 누른 것([`HubAsks`])을 넣고 상태의 사본
//! ([`HubAccountState`])을 본다. 창이 닫혀도 일은 끝까지 하고, 그사이 온 결과는 다음에 볼 때까지 남는다.
//!
//! 메인 루프는 일을 맡기고, 취소를 표시하고, 끝난 결과를 거두기만 한다. 키 저장소, 기록 파일, Hub는 크레이트의 스레드가
//! 기다린다. 페이지를 처음 열 때까지 그 스레드도 만들지 않는다.

mod attempts;
mod event;
mod held;
pub(crate) mod key_file;
mod key_state;
mod keys;
mod reading;
mod save_end;
mod saving;
mod slot_work;
mod state;
mod unsent;

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use tasty_account_hub::HubUrl;
use tasty_hub::HubAddress;
use tasty_hub_account::{
    Account, AccountOpened, CancelReason, ChangeEnd, ClearEnd, FetchEnd, Finished,
    ForgetAccountEnd, ForgetEnd, HubLink, KeyError, Login, NewKey, OsKeyStore, OwnClears,
    ReadError, RecordWrite, RecordsProblem, Reply, SIGN_IN_LIMIT, SaveEnd, SignIn, SignInFailure,
    SignInOptions, SignOutEnd, Snapshot, Storage, UnknownClear, UnlockEnd,
};
use winit::window::WindowId;

use crate::app::App;
use crate::app::files::os_open::PrivateUri;
use crate::view::SettingsView;
use crate::view::file_chooser::SaveTarget;

pub(crate) use event::HubEvent;
pub(crate) use key_state::{
    DamagedSlot, KeyAsk, KeyInput, KeyPopupFate, KeyStep, KeyTold, KeyWork, keys_moved,
};
use reading::Settled;
pub(crate) use saving::{Made, MadeSlot, SaveAsk, SaveNews, SlotMake};
use slot_work::Getting;
pub(crate) use slot_work::{hub_reason, is_about_slots};
pub(crate) use state::{
    BrowserStep, ForgetStep, HubAccountState, HubAsks, HubNotices, ItemsLeft, Listed, LoginState,
    PrivateText, SaveScreen, Seen, SignInState, SignOutStep, SlotDocument, SlotOrigin, SlotsState,
};
use unsent::{Clearing, Unsent};

type Wake = Arc<dyn Fn() + Send + Sync>;
type Connect = Box<dyn Fn() -> Result<Account, String>>;

/// 크레이트의 스레드가 끝낸 일.
enum Answer {
    /// 기기 이름을 읽었으면 함께 온다.
    Opened(AccountOpened, Option<String>),
    /// 몇 번째 시도의 결과인지 함께 온다.
    SignIn(u64, Result<Login, SignInFailure>),
    SignOut(SignOutEnd),
    Forgot(ForgetEnd),
    /// 몇 번째 읽기의 결과인지 함께 온다.
    Read(u64, Result<Snapshot, ReadError>),
    Settled(Settled),
    /// 어느 로그인의 어느 비우기인지 함께 온다.
    Cleared(u64, Clearing, Finished<ClearEnd>),
    /// 어느 로그인의 몇 번째 읽기인지 함께 온다.
    AccountForgotten(u64, u64, ForgetAccountEnd),
    /// 어느 로그인의 몇 번째 저장인지 함께 온다.
    Saved(u64, u64, Finished<SaveEnd>),
    Got(Getting, FetchEnd),
    /// 어느 로그인의 몇 번째 암호 작업인지 함께 온다.
    Unlocked(u64, u64, UnlockEnd),
    /// 비웠는지 모르는 손상된 칸이 있으면 함께 온다.
    KeysChanged(
        u64,
        u64,
        Finished<ChangeEnd>,
        Option<UnknownClear>,
        OwnClears,
    ),
    /// 어느 로그인의 몇 번째 확인인지 함께 온다.
    ChangeConfirmed(u64, u64, Finished<ChangeEnd>),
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
    seen: Seen,
    held: held::Held,
    unsent: Unsent,
    saves: saving::Saves,
    keys: keys::Keys,
    /// 로그아웃하는 동안 버려진 비우기.
    dropped_clears: Vec<Clearing>,
    /// 저장 칸을 읽은 횟수.
    reads: u64,
    /// 칸을 받으려 하거나 그만둔 횟수.
    gets: u64,
    /// 받아서 창에 줄 문서.
    document: Option<SlotDocument>,
    /// 지금까지 남긴 결과의 수.
    results: u64,
    /// 바꾸는 중인 기기 이름과 그 답.
    naming: Option<reading::Naming>,
    /// App이 쓸 복구 키의 파일.
    key_files: Vec<(NewKey, SaveTarget)>,
    /// 창이나 메인 창에 알릴 일.
    events: Vec<HubEvent>,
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
            seen: Seen::default(),
            held: held::Held::default(),
            unsent: Unsent::default(),
            saves: saving::Saves::default(),
            keys: keys::Keys::default(),
            dropped_clears: Vec::new(),
            reads: 0,
            gets: 0,
            document: None,
            results: 0,
            naming: None,
            key_files: Vec::new(),
            events: Vec::new(),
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
    fn serve(&mut self, mut asks: HubAsks, wake: &Wake) -> Option<(u64, PrivateUri)> {
        if self.stopping {
            return None;
        }
        // 본 것과 닫은 것은 창이 그린 상태의 것이다. 그 뒤에 온 결과를 거두기 전에 적용한다.
        self.seen.add(&asks.saw);
        for (list, n) in &asks.saw_rows {
            self.held.row_seen(*list, *n);
        }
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
        if let Some(id) = asks.close_result {
            self.close_result(id);
        }
        for (origin, kind) in std::mem::take(&mut asks.imported) {
            self.import_ended(origin, kind);
        }
        // 이미 온 결과가 받을 수 있는 일을 바꾼다.
        self.poll(wake);
        self.move_save_screen(asks.save_screen, wake);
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
        self.serve_slots(&asks, wake);
        self.serve_saves(&mut asks, wake);
        self.serve_keys(&mut asks, wake);
        if asks.refresh {
            // 짐작으로 둔 것은 읽은 목록으로 다시 정한다.
            if !self.has_guessed_conflict() {
                self.drop_seen_conflict();
            }
            self.read_slots(wake);
        }
        if let Some(name) = asks.device_name {
            self.set_device_name(&name, wake);
        }
        match asks.sign_in {
            Some(pages) => {
                let options = SignInOptions {
                    pages,
                    // 그 계정으로만 확인할 수 있다. 다른 계정이면 성립시키지 않는다.
                    account: self.unsure_account(),
                    limit: SIGN_IN_LIMIT,
                };
                self.sign_in(options, wake)
            }
            None if asks.open_browser_again => self.open_browser_again(),
            None => None,
        }
    }

    /// 앞의 열기가 아직 답하지 않았으면 다시 열지 않는다.
    fn open_browser_again(&mut self) -> Option<(u64, PrivateUri)> {
        let number = self.attempt.as_ref()?.number;
        let SignInState::Waiting { address, browser } = &mut self.state.sign_in else {
            return None;
        };
        if *browser == BrowserStep::Opening {
            return None;
        }
        *browser = BrowserStep::Opening;
        Some((number, address.clone()))
    }

    /// 저장된 로그인을 읽는다. 로그인했거나 다른 일을 하는 중이면 읽지 않는다. 로그아웃된 상태에서는 앞서 지우지 못한
    /// 항목을 크레이트가 다시 지운다. 성립한 로그인을 다시 읽지 못했으면 같은 로그인을 다시 읽는다. 만료된 뒤에는 읽지
    /// 않는다. 읽으면 만료됐다는 안내가 보통의 로그아웃으로 바뀐다.
    fn open(&mut self, wake: &Wake) {
        let busy = matches!(self.state.login, LoginState::Reading)
            || self.attempt.is_some()
            || self.state.forget == ForgetStep::Working;
        let signed_in = self.login.is_some() && !matches!(self.state.login, LoginState::Failed(_));
        if signed_in
            && self.state.slots != SlotsState::Loading
            && self.state.sign_out != SignOutStep::Working
        {
            self.read_slots(wake);
        }
        if busy || signed_in || matches!(self.state.login, LoginState::Expired { .. }) {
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
        let done = self.answer(wake, |(opened, name)| Answer::Opened(opened, name));
        let Some(account) = &self.account else {
            return;
        };
        let name = account.local().device_name();
        // 기록을 쓸 수 없으면 `opened`가 그 까닭을 말한다.
        let read = move |opened| {
            done((
                opened,
                name.wait()
                    .ok()
                    .and_then(Result::ok)
                    .map(reading::shown_name),
            ))
        };
        self.state.login = match account.open(read) {
            Ok(()) => LoginState::Reading,
            Err(error) => LoginState::Failed(error.to_string()),
        };
    }

    /// 로그아웃된 상태에서만 시작한다. 앞 시도가 있으면 새 시도로 바꾼다.
    fn sign_in(&mut self, options: SignInOptions, wake: &Wake) -> Option<(u64, PrivateUri)> {
        if !matches!(
            self.state.login,
            LoginState::SignedOut { .. } | LoginState::Expired { .. }
        ) {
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
                    browser: BrowserStep::Opening,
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
        // 결과를 버리면 새 복구 키를 잃는다. 되었는지 확인하지 못한 변경도 그렇다.
        let keys = &self.state.keys;
        let in_doubt = keys.is_working() || keys.unsure().is_some();
        let busy = self.state.sign_out == SignOutStep::Working || in_doubt;
        if !signed_in || busy {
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
        self.seen.sign_out = false;
    }

    /// 손상된 기록에서만 한다. 읽지 못한 기록과 더 새 판의 기록은 지우지 않는다.
    fn forget_records(&mut self, wake: &Wake) {
        let damaged = matches!(
            self.state.login,
            LoginState::Unusable(RecordsProblem::Damaged)
        );
        if !damaged || self.state.forget == ForgetStep::Working {
            return;
        }
        let done = self.answer(wake, Answer::Forgot);
        let Some(account) = &self.account else {
            return;
        };
        let asked = account.forget_records(done);
        self.forget_asked(asked);
    }

    /// 맡기지 못했으면 앞의 상태에서 바뀐 것이 없다. 항목은 이미 지우고 파일만 남았던 기록이면 여전히 파일만 남아 있다.
    fn forget_asked(&mut self, asked: std::io::Result<()>) {
        self.state.forget = match (asked, &self.state.forget) {
            (Ok(()), _) => ForgetStep::Working,
            (Err(error), ForgetStep::FileKept(_)) => ForgetStep::FileKept(error.to_string()),
            (Err(error), _) => ForgetStep::ItemsKept(KeyError::Unavailable(error.to_string())),
        };
        self.seen.forget = false;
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
                Answer::Opened(opened, name) => {
                    if let Some(name) = name {
                        self.state.device_name = name.into();
                    }
                    self.opened(opened, wake);
                }
                Answer::SignIn(number, result) => self.signed_in(number, result, wake),
                Answer::SignOut(end) => self.signed_out(end, wake),
                Answer::Forgot(end) => self.forgot(end, wake),
                Answer::Read(number, result) => self.slots_read(number, result, wake),
                Answer::Settled(settled) => self.settled(settled),
                Answer::Cleared(session, clearing, end) => {
                    self.cleared(session, clearing, end, wake);
                }
                Answer::Saved(session, number, end) => self.saved(session, number, end, wake),
                Answer::Got(getting, end) => self.got(getting, end, wake),
                Answer::Unlocked(session, number, end) => {
                    self.unlocked(session, number, end, wake);
                }
                Answer::KeysChanged(session, number, end, unknown, own) => {
                    self.keys_cleaned(session, number, own);
                    self.keys_changed(session, number, end, unknown, wake);
                }
                Answer::ChangeConfirmed(session, number, end) => {
                    self.change_confirmed(session, number, end, wake);
                }
                Answer::AccountForgotten(session, number, end) => {
                    self.account_forgotten(session, number, end, wake);
                }
            }
            self.show_profile();
        }
        self.poll_naming();
    }

    fn opened(&mut self, opened: AccountOpened, wake: &Wake) {
        self.login = None;
        // 기록이 더는 손상이 아니면 지우지 못한 까닭도 지난 일이다. 읽지 못했으면 아직 모른다.
        let may_be_damaged = matches!(
            opened,
            AccountOpened::Unusable(RecordsProblem::Damaged | RecordsProblem::Unreadable(_))
                | AccountOpened::Failed(_)
        );
        if !may_be_damaged {
            self.state.forget.drop_failure();
        }
        let mut written = None;
        self.state.login = match opened {
            AccountOpened::SignedIn {
                login,
                storage,
                record,
            } => {
                written = Some(record);
                self.use_login(login);
                LoginState::SignedIn { storage }
            }
            AccountOpened::SignedOut {
                key_store,
                left,
                record,
            } => {
                self.drop_held();
                // 남은 항목을 지워 본 뒤의 값이다. 로그아웃이 알린 것만 고치고 새로 알리지는 않는다.
                let was = self.state.notices.items_left.clone();
                self.state.notices.items_left.take_if(|told| {
                    told.items = left;
                    told.record = record.clone();
                    !left.login && !left.key
                });
                // 달라진 알림은 새 글이다.
                self.seen.items_left &= self.state.notices.items_left == was;
                written = Some(record);
                LoginState::SignedOut { key_store }
            }
            AccountOpened::Locked(error) => LoginState::Locked(error),
            AccountOpened::Unusable(problem) => LoginState::Unusable(problem),
            AccountOpened::Failed(reason) => LoginState::Failed(reason),
        };
        if let Some(record) = written {
            self.note_record(record);
        }
        if self.login.is_none() {
            self.leave_slots();
        } else if self.state.keys.unsure().is_some() {
            self.confirm_change(wake);
        } else {
            self.read_slots(wake);
        }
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
                self.leave_slots();
                self.use_login(login);
                // 확인하려고 다시 로그인했으면 그 결과가 말한다.
                let asked = self.state.keys.unsure().is_none();
                if asked && current.is_none_or(|attempt| !attempt.closed) {
                    self.events.push(HubEvent::SignedIn);
                }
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

    /// 기록을 쓴 결과를 옮긴다. 로그인을 바꾸는 일이면 `login`을 먼저 바꾼 뒤에 부른다.
    fn note_record(&mut self, record: RecordWrite) {
        // 로그인이 기록을 쓰지 못해 메모리에만 있으면, 쓰지 못한 변경을 되돌린 기록은 파일과 같다. 그래도 로그인은 저장되지 않았다.
        let record = match (&self.state.login, record) {
            (
                LoginState::SignedIn {
                    storage: Storage::MemoryNoRecord(reason),
                },
                RecordWrite::Written,
            ) => RecordWrite::InMemory(reason.clone()),
            (_, record) => record,
        };
        self.state.record_unsaved = match record {
            RecordWrite::Written => {
                self.record_closed = false;
                None
            }
            RecordWrite::InMemory(reason) => (!self.record_closed).then_some(reason),
        };
    }

    fn signed_out(&mut self, end: SignOutEnd, wake: &Wake) {
        self.seen.sign_out = false;
        self.state.sign_out = SignOutStep::Idle;
        let mut written = None;
        let items_left = match end {
            SignOutEnd::KeyKept(error) => {
                self.tell_dropped_clears();
                self.state.sign_out = SignOutStep::KeyKept(error);
                self.events.push(HubEvent::SignOutFailed);
                return self.resume_saves(wake);
            }
            SignOutEnd::LoginKept { error, record } => {
                self.tell_dropped_clears();
                self.note_record(record);
                self.state.sign_out = SignOutStep::LoginKept(error);
                self.events.push(HubEvent::SignOutFailed);
                // 데이터 키가 지워져 앞의 목록과 받은 칸으로는 아무것도 할 수 없다.
                self.drop_received();
                self.read_slots(wake);
                return self.resume_saves(wake);
            }
            SignOutEnd::AlreadyOut => None,
            SignOutEnd::SignedOut {
                items_left,
                record,
                link,
            } => {
                written = Some(record.clone());
                self.note_link(link);
                items_left.map(|(items, reason)| ItemsLeft {
                    items,
                    reason,
                    record,
                })
            }
        };
        // 끊지 못한 연결과 남은 항목이 함께 있으면 연결만 알린다.
        if self.state.notices.link_left {
            self.events.push(HubEvent::LinkLeft);
        } else if items_left.is_some() {
            self.events.push(HubEvent::ItemsLeft);
        }
        self.login = None;
        self.leave_slots();
        self.drop_held();
        self.dropped_clears.clear();
        let key_store = match &self.state.login {
            LoginState::SignedIn {
                storage: Storage::MemoryNoKeyStore(error),
            } => Some(error.clone()),
            _ => items_left.as_ref().map(|left| left.reason.clone()),
        };
        self.state.login = LoginState::SignedOut { key_store };
        if let Some(record) = written {
            self.note_record(record);
        }
        self.state.notices.items_left = items_left;
        self.seen.items_left = false;
    }

    fn note_link(&mut self, link: HubLink) {
        self.state.notices.link_left = link == HubLink::MayRemain;
        self.seen.link_left = false;
    }

    fn forgot(&mut self, end: ForgetEnd, wake: &Wake) {
        self.seen.forget = false;
        self.state.forget = ForgetStep::Idle;
        match end {
            ForgetEnd::NotDamaged(opened) => self.opened(opened, wake),
            ForgetEnd::ItemsKept(error) => self.state.forget = ForgetStep::ItemsKept(error),
            ForgetEnd::Forgotten { link, file_kept } => {
                // 파일만 다시 옮길 때는 Hub에 요청하지 않는다. 그 결과가 앞서 끊지 못했다는 알림을 지우면 안 된다.
                if let Some(link) = link {
                    self.note_link(link);
                    if link == HubLink::MayRemain {
                        self.events.push(HubEvent::LinkLeft);
                    }
                }
                self.state.login = match file_kept {
                    None => {
                        self.drop_held();
                        self.state.device_name = PrivateText::default();
                        self.events.push(HubEvent::Forgotten);
                        LoginState::SignedOut { key_store: None }
                    }
                    Some(reason) => {
                        self.state.forget = ForgetStep::FileKept(reason);
                        LoginState::Unusable(RecordsProblem::Damaged)
                    }
                };
            }
        }
    }

    /// 브라우저를 여는 일이 끝났다. 열지 못해도 로그인은 계속 기다린다.
    pub(crate) fn browser_answered(&mut self, number: u64, opened: bool) {
        let current = self.attempt.as_ref().is_some_and(|a| a.number == number);
        if let SignInState::Waiting { browser, .. } = &mut self.state.sign_in
            && current
        {
            *browser = if opened {
                BrowserStep::Opened
            } else {
                BrowserStep::Failed
            };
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
        self.drop_results_seen_in_the_window();
        self.leave_get();
        self.close_save_screen();
        let seen = std::mem::take(&mut self.seen);
        self.close_key_told(seen.key_told);
        if seen.link_left {
            self.state.notices.link_left = false;
        }
        if seen.items_left {
            self.state.notices.items_left = None;
        }
        if seen.sign_out {
            self.state.sign_out.drop_failure();
        }
        if seen.forget {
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
        self.poll_slot_makes();
        self.poll_key_files();
        self.show_hub_account();
    }

    /// 끝난 일을 거둬 설정 창에 보인다.
    pub(crate) fn poll_hub_account(&mut self) {
        let wake = self.services.reply_wake();
        self.state.hub_account.poll(&wake);
        self.poll_slot_makes();
        self.poll_key_files();
        self.show_hub_account();
    }

    /// 지금 상태와 알릴 일을 열린 설정 창에 준다. 창이 없으면 알릴 일만 메인 창에 띄운다.
    pub(crate) fn show_hub_account(&mut self) {
        let events = std::mem::take(&mut self.state.hub_account.events);
        let document = self.state.hub_account.take_document();
        let news = self.state.hub_account.take_save_news();
        let view = self
            .view
            .active_modal_id()
            .and_then(|id| self.view.views.get_mut(&id))
            .and_then(|view| view.as_any_mut().downcast_mut::<SettingsView>());
        if let Some(view) = view {
            view.show_hub_account(self.state.hub_account.state());
            view.tell_hub_events(&events);
            if let Some(document) = document {
                view.accept_hub_document(document);
            }
            for (screen, news) in news {
                view.hear_hub_save(screen, news);
            }
            return;
        }
        for (message, kind) in events.iter().filter_map(|event| event.toast(false)) {
            self.toast_settings_result(message, kind);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
