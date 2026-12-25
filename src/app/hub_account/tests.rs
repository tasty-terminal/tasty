//! 가짜 Hub와 가짜 키 저장소로 앱의 로그인 서비스를 잰다.

mod cleared_tests;
pub(crate) mod fake;
mod get_tests;
mod key_popup_tests;
pub(crate) mod key_tests;
mod result_tests;
mod save_end_tests;
pub(crate) mod save_tests;
mod slots_tests;
pub(crate) mod stored;
pub(crate) mod unsure_tests;
#[cfg(target_os = "linux")]
mod window_tests;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use tasty_account_hub::SlotId;
use tasty_hub_account::{Item, LeftItems, Pages, SnapshotMark};
use tasty_utils::local_path::LocalPathExt as _;

use super::*;
#[cfg(debug_assertions)]
use crate::test_support::EnvVarGuard;
use crate::test_support::rerun_alone;
use fake::{FakeHub, FakeStore, REVOKE, SECRET, TOKEN};

const WAIT: Duration = Duration::from_secs(20);
const RECORD: &str = "hub-account.json";

pub(crate) fn pages() -> Pages {
    Pages {
        done: "page-done".to_owned(),
        denied: "page-denied".to_owned(),
        failed: "page-failed".to_owned(),
    }
}

fn denied() -> KeyError {
    KeyError::Denied("the key store refused".to_owned())
}

fn unavailable() -> KeyError {
    KeyError::Unavailable("no key store".to_owned())
}

/// 가짜 Hub와 키 저장소를 쓰는 서비스로 바꾼다. 돌려준 수는 계정을 만든 횟수다.
pub(crate) fn use_fakes(
    service: &mut HubAccount,
    hub: &FakeHub,
    store: &FakeStore,
    home: &std::path::Path,
) -> Arc<AtomicUsize> {
    let connects = Arc::new(AtomicUsize::new(0));
    let (count, home) = (connects.clone(), home.to_owned());
    let (url, store) = (HubUrl::parse(&hub.url).expect("an address"), store.clone());
    service.connect = Box::new(move || {
        count.fetch_add(1, Ordering::SeqCst);
        Account::start(&home, &url, Box::new(store.clone())).map_err(|error| error.to_string())
    });
    connects
}

/// 가짜 Hub와 키 저장소를 쓰는 서비스 하나. 설정 창의 시험도 쓴다.
pub(crate) struct Rig {
    pub(crate) hub: FakeHub,
    pub(crate) store: FakeStore,
    pub(crate) home: tempfile::TempDir,
    pub(crate) service: HubAccount,
    connects: Arc<AtomicUsize>,
    wakes: Arc<AtomicUsize>,
    wake: Wake,
    /// 마지막으로 읽은 상태.
    shown: Option<SnapshotMark>,
}

impl Rig {
    pub(crate) fn new() -> Self {
        let (hub, store) = (FakeHub::start(), FakeStore::default());
        let home = tempfile::tempdir().expect("a home");
        let mut service = HubAccount::default();
        let connects = use_fakes(&mut service, &hub, &store, home.path());
        let wakes = Arc::new(AtomicUsize::new(0));
        let count = wakes.clone();
        Self {
            hub,
            store,
            home,
            service,
            connects,
            wakes,
            wake: Arc::new(move || {
                count.fetch_add(1, Ordering::SeqCst);
            }),
            shown: None,
        }
    }

    /// 로그인된 기기.
    pub(crate) fn signed_in() -> Self {
        let mut rig = Self::new();
        rig.open();
        rig.sign_in();
        rig
    }

    pub(crate) fn ask(&mut self, asks: HubAsks) -> Option<(u64, PrivateUri)> {
        self.service.serve(asks, &self.wake)
    }

    pub(crate) fn state(&self) -> &HubAccountState {
        self.service.state()
    }

    /// 메인 루프처럼 결과를 거두며 조건을 기다린다.
    pub(crate) fn until(&mut self, what: &str, done: impl Fn(&HubAccountState) -> bool) {
        let end = Instant::now() + WAIT;
        while !done(self.state()) {
            assert!(Instant::now() < end, "{what}: {:?}", self.state());
            tasty_utils::time::sleep(Duration::from_millis(1));
            self.service.poll(&self.wake);
        }
    }

    /// 결과를 거두지 않고, 메인 루프를 깨운 일이 하나 더 끝나기를 기다린다.
    fn wait_for_wake(&self, before: usize) {
        let end = Instant::now() + WAIT;
        while self.wakes.load(Ordering::SeqCst) <= before {
            assert!(Instant::now() < end, "the main loop was not woken");
            tasty_utils::time::sleep(Duration::from_millis(1));
        }
    }

    pub(crate) fn open(&mut self) {
        self.ask(HubAsks {
            open: true,
            ..HubAsks::default()
        });
        self.until("the stored login", |state| {
            state.login != LoginState::Reading
        });
    }

    fn start(&mut self) -> (u64, PrivateUri) {
        let asks = HubAsks {
            sign_in: Some(pages()),
            ..HubAsks::default()
        };
        self.ask(asks).expect("an address")
    }

    pub(crate) fn sign_in(&mut self) {
        let (_, address) = self.start();
        let page = self.hub.approve(address.expose());
        self.until("the sign in", |state| {
            matches!(state.login, LoginState::SignedIn { .. })
        });
        assert_eq!(page.join().expect("the browser"), "page-done");
    }

    fn ask_sign_out(&mut self) {
        self.ask(HubAsks {
            sign_out: true,
            ..HubAsks::default()
        });
    }

    pub(crate) fn sign_out(&mut self) {
        self.ask_sign_out();
        self.until("the sign out", |state| {
            state.sign_out != SignOutStep::Working
        });
    }

    fn ask_forget(&mut self) {
        self.ask(HubAsks {
            forget_records: true,
            ..HubAsks::default()
        });
        self.until("the record", |state| state.forget != ForgetStep::Working);
    }

    /// 로그인이 저장돼 있는데 기록이 손상된 기기. 파일을 옮길 이름이 모두 쓰여 옮기지 못한다.
    pub(crate) fn damaged_and_stuck() -> Self {
        let mut rig = Self::signed_in();
        rig.restart();
        rig.write_record("{ broken");
        for n in 1..=9 {
            std::fs::write(rig.backup(n), "taken").expect("a backup");
        }
        rig.open();
        assert_eq!(rig.state().login, DAMAGED);
        rig
    }

    fn backup(&self, n: usize) -> std::path::PathBuf {
        let name = match n {
            1 => format!("{RECORD}.bak"),
            n => format!("{RECORD}.bak.{n}"),
        };
        self.home.path().join_local(&name)
    }

    fn file_kept(&self) -> bool {
        matches!(&self.state().forget, ForgetStep::FileKept(reason) if !reason.is_empty())
    }

    fn saw(&mut self) {
        self.ask(HubAsks {
            saw: Seen::ALL,
            ..HubAsks::default()
        });
    }

    /// 알리려고 모아 둔 일을 거둔다.
    pub(crate) fn events(&mut self) -> Vec<HubEvent> {
        std::mem::take(&mut self.service.events)
    }

    /// 받은 칸의 문서를 창 대신 가져간다.
    pub(crate) fn document(&mut self) -> Option<SlotDocument> {
        self.service.take_document()
    }

    /// 크레이트가 준 것처럼 결과를 넣고 거둔다.
    fn answer(&mut self, answer: Answer) {
        self.service.answers_tx.send(answer).expect("the service");
        self.service.poll(&self.wake);
    }

    /// 로그아웃이 데이터 키만 지우고 토큰은 지우지 못했다.
    pub(crate) fn stop_the_sign_out(&mut self) {
        self.answer(Answer::SignOut(SignOutEnd::LoginKept {
            error: denied(),
            record: RecordWrite::Written,
        }));
    }

    /// 맡긴 기록의 일이 모두 끝난 뒤 그 답을 거둔다.
    fn record_told(&mut self) {
        let account = self.service.account.as_ref().expect("an account");
        let flush = account.local().flush();
        let end = Instant::now() + WAIT;
        while flush.poll().is_none() {
            assert!(Instant::now() < end, "the record was not told");
            tasty_utils::time::sleep(Duration::from_millis(1));
        }
        self.service.poll(&self.wake);
    }

    /// 접수한 일을 마치고 끈 뒤 다시 켠다.
    pub(crate) fn restart(&mut self) {
        self.finish_shutdown();
        self.service = HubAccount::default();
        self.connects = use_fakes(&mut self.service, &self.hub, &self.store, self.home.path());
    }

    fn finish_shutdown(&mut self) {
        let end = Instant::now() + WAIT;
        while self.service.poll_shutdown() != 0 {
            assert!(Instant::now() < end, "the shutdown did not finish");
            tasty_utils::time::sleep(Duration::from_millis(1));
        }
    }

    pub(crate) fn record(&self) -> std::path::PathBuf {
        self.home.path().join_local(RECORD)
    }

    /// 기록 파일의 자리에 폴더를 두어 쓰지 못하게 한다.
    pub(crate) fn record_cannot_be_written(&self) {
        if self.record().exists() {
            std::fs::remove_file(self.record()).expect("remove");
        }
        std::fs::create_dir(self.record()).expect("a folder in its place");
    }

    pub(crate) fn write_record(&self, text: &str) {
        std::fs::write(self.record(), text).expect("the record");
    }
}

fn nothing_left() -> ItemsLeft {
    ItemsLeft {
        items: LeftItems::default(),
        reason: unavailable(),
        record: RecordWrite::Written,
    }
}

const SIGNED_OUT: LoginState = LoginState::SignedOut { key_store: None };
const DAMAGED: LoginState = LoginState::Unusable(RecordsProblem::Damaged);

fn stored() -> LoginState {
    LoginState::SignedIn {
        storage: Storage::System,
    }
}

/// 페이지를 열기 전에는 계정을 만들지도 않는다. 열어도 로그인한 적이 없으면 키 저장소를 부르지 않는다.
#[test]
fn nothing_is_read_before_the_page_opens() {
    let mut rig = Rig::new();
    rig.service.poll(&rig.wake);
    rig.ask(HubAsks::default());
    rig.ask_sign_out();
    rig.service.window_closed();
    assert_eq!(rig.connects.load(Ordering::SeqCst), 0);
    assert_eq!(rig.state(), &HubAccountState::default());
    rig.open();
    assert_eq!(rig.connects.load(Ordering::SeqCst), 1);
    assert_eq!(rig.state().login, SIGNED_OUT);
    assert_eq!(rig.store.state().calls, 0);
    // 로그인한 기기는 다시 켜고 페이지를 열 때 읽는다.
    rig.sign_in();
    rig.restart();
    let before = rig.store.state().calls;
    rig.ask(HubAsks::default());
    assert_eq!(rig.store.state().calls, before);
    rig.open();
    assert!(rig.store.state().calls > before);
    assert_eq!(rig.state().login, stored());
}

#[test]
fn an_account_that_cannot_start_says_why_and_can_be_tried_again() {
    let mut rig = Rig::new();
    let works = std::mem::replace(
        &mut rig.service.connect,
        Box::new(|| Err("no home".to_owned())),
    );
    rig.open();
    assert_eq!(rig.state().login, LoginState::Failed("no home".to_owned()));
    rig.service.connect = works;
    rig.open();
    assert_eq!(rig.state().login, SIGNED_OUT);
}

/// 끝난 까닭이 갈래마다 그대로 창에 간다.
#[test]
fn every_end_of_a_sign_in_keeps_its_reason() {
    let mut rig = Rig::new();
    rig.open();
    let canceled = |reason| SignInFailure::Canceled(reason);
    for expected in [
        canceled(CancelReason::User),
        canceled(CancelReason::Timeout),
        SignInFailure::Denied,
        SignInFailure::Failed,
    ] {
        let (_, address) = rig.start();
        assert_eq!(
            rig.state().sign_in,
            SignInState::Waiting {
                address: address.clone(),
                browser: BrowserStep::Opening
            }
        );
        match expected {
            SignInFailure::Canceled(CancelReason::User) => {
                rig.ask(HubAsks {
                    cancel_sign_in: true,
                    ..HubAsks::default()
                });
            }
            SignInFailure::Canceled(reason) => {
                let attempt = rig.service.attempt.as_ref().expect("an attempt");
                assert!(attempt.sign_in.cancel(reason));
            }
            SignInFailure::Denied => {
                rig.hub.deny(address.expose());
            }
            _ => {
                rig.hub.refuse(TOKEN, 503, "{}");
                rig.hub.approve(address.expose());
            }
        }
        rig.until("the end of the sign in", |state| {
            matches!(state.sign_in, SignInState::Ended(_))
        });
        assert_eq!(rig.state().sign_in, SignInState::Ended(expected));
        assert_eq!(rig.state().login, SIGNED_OUT);
        assert!(rig.service.attempt.is_none());
    }
}

/// 다시 누르면 새 시도만 보이고, 앞 시도의 끝은 새 시도를 건드리지 않는다.
#[test]
fn signing_in_again_shows_only_the_new_attempt() {
    let mut rig = Rig::new();
    rig.open();
    let (first, old) = rig.start();
    let (second, new) = rig.start();
    assert_ne!((first, &old), (second, &new));
    rig.service.poll(&rig.wake);
    let waiting = |browser| SignInState::Waiting {
        address: new.clone(),
        browser,
    };
    assert_eq!(rig.state().sign_in, waiting(BrowserStep::Opening));
    rig.service.browser_answered(first, false);
    assert_eq!(
        rig.state().sign_in,
        waiting(BrowserStep::Opening),
        "an old browser"
    );
    rig.service.browser_answered(second, false);
    assert_eq!(rig.state().sign_in, waiting(BrowserStep::Failed));
    let page = rig.hub.approve(new.expose());
    rig.until("the sign in", |state| state.login == stored());
    assert_eq!(page.join().expect("the browser"), "page-done");
    assert_eq!(rig.state().sign_in, SignInState::Idle);
}

/// 앞 시도가 성립한 답이 늦게 와도 로그인된 상태로 끝나고, 뒤 시도는 기다리지 않는다.
#[test]
fn a_login_that_was_made_just_before_the_next_attempt_counts() {
    let mut rig = Rig::new();
    rig.open();
    let (_, address) = rig.start();
    let before = rig.wakes.load(Ordering::SeqCst);
    rig.hub.approve(address.expose());
    rig.wait_for_wake(before);
    let late = rig.service.answers_rx.try_recv().expect("the login");
    rig.start();
    rig.answer(late);
    rig.until("the login", |state| state.login == stored());
    rig.service.poll(&rig.wake);
    assert_eq!(rig.state().sign_in, SignInState::Idle);
    assert!(rig.service.attempt.is_none());
}

/// 창을 닫으면 로그인을 그만두고 다음 창에 아무것도 보이지 않는다.
#[test]
fn closing_the_window_ends_the_sign_in_without_a_trace() {
    let mut rig = Rig::new();
    rig.open();
    // 기다리는 중에 닫는다.
    let (_, address) = rig.start();
    rig.service.window_closed();
    rig.until("the end of the sign in", |state| {
        state.sign_in == SignInState::Idle
    });
    assert!(rig.service.attempt.is_none());
    // 실패한 까닭을 보는 중에 닫는다.
    rig.start();
    rig.ask(HubAsks {
        cancel_sign_in: true,
        ..HubAsks::default()
    });
    rig.service.poll(&rig.wake);
    assert!(matches!(rig.state().sign_in, SignInState::Ended(_)));
    rig.service.window_closed();
    assert_eq!(rig.state().sign_in, SignInState::Idle);
    // 이미 실패했지만 그 답을 거두기 전에 닫는다.
    let (_, denied) = rig.start();
    let before = rig.wakes.load(Ordering::SeqCst);
    rig.hub.deny(denied.expose());
    rig.wait_for_wake(before);
    rig.service.window_closed();
    rig.service.poll(&rig.wake);
    assert_eq!(rig.state().sign_in, SignInState::Idle);
    assert_eq!(rig.state().login, SIGNED_OUT);
    assert_eq!(rig.hub.count(TOKEN), 0);
    assert_ne!(address, denied);
}

/// 닫기 직전에 성립한 로그인은 남는다.
#[test]
fn a_login_made_before_the_window_closed_stays() {
    let mut rig = Rig::new();
    rig.open();
    let (_, address) = rig.start();
    let before = rig.wakes.load(Ordering::SeqCst);
    rig.hub.approve(address.expose());
    rig.wait_for_wake(before);
    rig.service.window_closed();
    rig.until("the login", |state| state.login == stored());
    assert_eq!(rig.state().sign_in, SignInState::Idle);
}

/// 두 번 눌러도 한 번만 한다. 연결을 끊지 못했으면 그것만 알린다.
#[test]
fn signing_out_is_done_once_and_tells_a_link_that_remains() {
    for refused in [false, true] {
        let mut rig = Rig::signed_in();
        if refused {
            rig.hub.refuse(REVOKE, 500, "{}");
        }
        rig.ask_sign_out();
        assert_eq!(rig.state().sign_out, SignOutStep::Working);
        rig.ask_sign_out();
        rig.sign_out();
        assert_eq!(rig.hub.count(REVOKE), 1);
        let expected = HubAccountState {
            login: SIGNED_OUT,
            session: rig.state().session,
            dropped: rig.state().dropped,
            notices: HubNotices {
                link_left: refused,
                items_left: None,
            },
            ..HubAccountState::default()
        };
        assert_eq!(rig.state(), &expected);
        assert!(rig.store.state().items.is_empty());
    }
}

/// 성립한 직후 어디에 두었는지 읽는 동안의 로그아웃은 받지 않는다. 받으면 늦게 온 답이 로그인을 되살린다.
#[test]
fn signing_out_waits_until_the_new_login_was_read() {
    let mut rig = Rig::new();
    rig.open();
    let (_, address) = rig.start();
    rig.hub.approve(address.expose());
    rig.until("the login", |state| state.login == LoginState::Reading);
    rig.service.sign_out(&rig.wake);
    assert_eq!(rig.state().sign_out, SignOutStep::Idle);
    rig.until("where it is kept", |state| state.login == stored());
    rig.sign_out();
    assert_eq!(rig.state().login, SIGNED_OUT);
}

/// 지우지 못하면 로그인된 상태로 남고 다시 할 수 있다.
#[test]
fn a_sign_out_that_could_not_delete_stays_signed_in() {
    let mut rig = Rig::signed_in();
    rig.store.state().delete_error = Some(denied());
    // 앞서 본 것이 창을 연 동안 새로 온 실패까지 본 것으로 만들지 않는다.
    rig.saw();
    rig.sign_out();
    rig.service.window_closed();
    assert_eq!(rig.state().sign_out, SignOutStep::LoginKept(denied()));
    assert_eq!(rig.state().login, stored());
    rig.answer(Answer::SignOut(SignOutEnd::KeyKept(denied())));
    assert_eq!(rig.state().sign_out, SignOutStep::KeyKept(denied()));
    assert_eq!(rig.state().login, stored());
    // 보지 않은 실패는 창을 닫아도 남고, 본 실패는 사라진다.
    rig.service.window_closed();
    assert_eq!(rig.state().sign_out, SignOutStep::KeyKept(denied()));
    rig.saw();
    rig.service.window_closed();
    assert_eq!(rig.state().sign_out, SignOutStep::Idle);
    rig.sign_out();
    rig.ask(HubAsks {
        close_sign_out_failure: true,
        ..HubAsks::default()
    });
    assert_eq!(rig.state().sign_out, SignOutStep::Idle);
    assert_eq!(rig.hub.count(REVOKE), 0);
    rig.store.state().delete_error = None;
    rig.sign_out();
    assert_eq!(rig.state().login, SIGNED_OUT);
    assert_eq!(rig.hub.count(REVOKE), 1);
}

/// 로그아웃하는 동안 창을 닫아도 끝까지 하고, 그 결과는 볼 때까지 남는다.
#[test]
fn a_result_that_came_without_a_window_waits_to_be_seen() {
    let mut rig = Rig::signed_in();
    rig.hub.refuse(REVOKE, 500, "{}");
    let (held, release) = rig.hub.hold(REVOKE);
    // 앞서 본 것이 새 결과까지 본 것으로 만들지 않는다.
    rig.saw();
    rig.ask_sign_out();
    held.recv_timeout(WAIT).expect("the request");
    rig.service.window_closed();
    assert_eq!(rig.state().sign_out, SignOutStep::Working);
    drop(release);
    rig.until("the sign out", |state| state.sign_out == SignOutStep::Idle);
    assert!(rig.state().notices.link_left);
    // 설정은 열었지만 이 페이지를 보지 않고 닫는다.
    rig.service.window_closed();
    rig.open();
    assert!(rig.state().notices.link_left);
    rig.saw();
    assert!(rig.state().notices.link_left, "it stays while it is shown");
    rig.service.window_closed();
    assert_eq!(rig.state().notices, HubNotices::default());
}

/// 키 저장소가 없어진 기기에서 로그아웃하면 남은 항목을 알리고, 다음에 열 때 지워진 만큼 고친다.
#[test]
fn items_left_behind_are_told_until_they_are_deleted() {
    let mut rig = Rig::signed_in();
    rig.restart();
    rig.store.state().open_error = Some(unavailable());
    rig.open();
    let no_store = LoginState::SignedOut {
        key_store: Some(unavailable()),
    };
    assert_eq!(rig.state().login, no_store);
    assert_eq!(rig.state().notices.items_left, None, "nobody signed out");
    rig.sign_in();
    let storage = Storage::MemoryNoKeyStore(unavailable());
    assert_eq!(rig.state().login, LoginState::SignedIn { storage });
    rig.sign_out();
    assert_eq!(rig.state().login, no_store);
    let left = rig.state().notices.items_left.clone().expect("items");
    assert!(left.items.login);
    assert_eq!(left.reason, unavailable());
    assert_eq!(left.record, RecordWrite::Written);
    assert!(!rig.state().notices.link_left);
    // 닫은 알림만 사라진다.
    let both = HubNotices {
        link_left: true,
        items_left: Some(left.clone()),
    };
    rig.service.state.notices = both.clone();
    rig.ask(HubAsks {
        close_link_notice: true,
        ..HubAsks::default()
    });
    assert_eq!(rig.state().notices.items_left, both.items_left);
    assert!(!rig.state().notices.link_left);
    rig.service.window_closed();
    // 로그인 정보만 지워지고 키가 남았다.
    let key = LeftItems {
        login: false,
        key: true,
        key_unmarked: false,
    };
    rig.answer(Answer::Opened(
        AccountOpened::SignedOut {
            key_store: None,
            left: key,
            record: RecordWrite::Written,
        },
        None,
    ));
    let told = ItemsLeft { items: key, ..left };
    assert_eq!(rig.state().notices.items_left, Some(told));
    // 저장소가 돌아오면 여는 것이 모두 지운다.
    rig.store.state().open_error = None;
    rig.open();
    assert_eq!(rig.state().notices.items_left, None);
    assert!(!rig.store.state().items.contains_key(&Item::Login));
    // 여는 것만으로 새로 알리지 않는다.
    rig.answer(Answer::Opened(
        AccountOpened::SignedOut {
            key_store: None,
            left: key,
            record: RecordWrite::Written,
        },
        None,
    ));
    assert_eq!(rig.state().notices.items_left, None);
}

/// 남은 항목의 알림은 기록을 실제로 썼는지도 안다. 기록 알림을 닫아도, 창을 닫았다가 다시 읽어도 그대로다.
#[test]
fn items_left_tell_whether_the_record_was_written() {
    let mut rig = Rig::signed_in();
    rig.restart();
    let good = std::fs::read(rig.record()).expect("the record");
    rig.store.state().open_error = Some(unavailable());
    rig.open();
    std::fs::remove_file(rig.record()).expect("remove");
    std::fs::create_dir(rig.record()).expect("a folder in its place");
    rig.sign_in();
    rig.sign_out();
    let unwritten = |rig: &Rig| {
        let left = rig.state().notices.items_left.clone().expect("items");
        assert!(left.items.login);
        matches!(left.record, RecordWrite::InMemory(reason) if !reason.is_empty())
    };
    assert!(unwritten(&rig));
    rig.ask(HubAsks {
        close_record_notice: true,
        ..HubAsks::default()
    });
    assert_eq!(rig.state().record_unsaved, None);
    assert!(unwritten(&rig));
    rig.service.window_closed();
    rig.open();
    assert_eq!(rig.state().record_unsaved, None);
    assert!(unwritten(&rig));
    // 다시 읽는 동안 기록을 썼으면 썼다고 한다. 항목은 아직 남아 있다.
    std::fs::remove_dir(rig.record()).expect("remove the folder");
    std::fs::write(rig.record(), good).expect("the record");
    rig.open();
    assert!(!unwritten(&rig));
}

/// 로그아웃한 것을 기록에 쓰지 못하면 까닭을 알린다. 닫은 뒤에는 한 번 쓰고 나서 또 실패할 때만 다시 알린다.
#[test]
fn a_record_that_was_not_written_is_told_until_it_is_written() {
    let mut rig = Rig::signed_in();
    let good = std::fs::read(rig.record()).expect("the record");
    rig.record_cannot_be_written();
    rig.sign_out();
    assert_eq!(rig.state().login, SIGNED_OUT);
    let told = rig.state().record_unsaved.clone().expect("a reason");
    assert!(!told.is_empty());
    assert_eq!(rig.state().notices, HubNotices::default());
    // 다른 알림과 달리 보고 닫아도 남는다.
    rig.saw();
    rig.service.window_closed();
    rig.open();
    assert_eq!(rig.state().record_unsaved, Some(told));
    rig.ask(HubAsks {
        close_record_notice: true,
        ..HubAsks::default()
    });
    assert_eq!(rig.state().record_unsaved, None);
    rig.open();
    assert_eq!(rig.state().record_unsaved, None, "it was closed");
    // 기록을 쓸 수 없는 동안 로그인하면 로그인도 메모리에만 있다. 아직 한 번도 쓰지 못했으므로 알리지 않는다.
    rig.sign_in();
    let in_memory = |state: &HubAccountState| {
        matches!(
            &state.login,
            LoginState::SignedIn {
                storage: Storage::MemoryNoRecord(_)
            }
        )
    };
    assert!(in_memory(rig.state()), "{:?}", rig.state());
    assert_eq!(rig.state().record_unsaved, None);
    // 쓴 뒤 다시 실패하면 알린다.
    std::fs::remove_dir(rig.record()).expect("remove the folder");
    std::fs::write(rig.record(), good).expect("the record");
    rig.sign_out();
    assert_eq!(rig.state().record_unsaved, None);
    rig.record_cannot_be_written();
    rig.sign_in();
    assert!(in_memory(rig.state()), "{:?}", rig.state());
    assert!(rig.state().record_unsaved.is_some());
}

#[test]
fn signing_in_and_closing_drop_the_notices() {
    let mut rig = Rig::new();
    rig.open();
    let notices = HubNotices {
        link_left: true,
        items_left: Some(nothing_left()),
    };
    rig.service.state.notices = notices.clone();
    rig.ask(HubAsks {
        close_items_notice: true,
        ..HubAsks::default()
    });
    assert!(rig.state().notices.link_left);
    assert_eq!(rig.state().notices.items_left, None);
    rig.service.state.notices = notices;
    rig.start();
    assert_eq!(rig.state().notices, HubNotices::default());
}

/// 손상된 기록만 지운다. 지우지 못하면 까닭을 보이고 다시 할 수 있다.
#[test]
fn only_a_damaged_record_can_be_forgotten() {
    let mut rig = Rig::signed_in();
    rig.restart();
    let newer = r#"{"version": 99}"#;
    rig.write_record(newer);
    rig.open();
    assert_eq!(
        rig.state().login,
        LoginState::Unusable(RecordsProblem::Newer)
    );
    rig.ask(HubAsks {
        forget_records: true,
        ..HubAsks::default()
    });
    assert_eq!(rig.state().forget, ForgetStep::Idle, "it is not accepted");
    assert_eq!(
        std::fs::read_to_string(rig.record()).expect("record"),
        newer
    );
    rig.write_record("{ broken");
    rig.open();
    assert_eq!(rig.state().login, DAMAGED);
    // 이 상태에서는 로그인을 시작하지 않는다.
    let asks = HubAsks {
        sign_in: Some(pages()),
        ..HubAsks::default()
    };
    assert!(rig.ask(asks).is_none());
    rig.store.state().delete_error = Some(denied());
    rig.ask_forget();
    assert_eq!(rig.state().forget, ForgetStep::ItemsKept(denied()));
    assert_eq!(rig.state().login, DAMAGED);
    rig.service.window_closed();
    assert_eq!(rig.state().forget, ForgetStep::ItemsKept(denied()));
    rig.ask(HubAsks {
        close_forget_failure: true,
        ..HubAsks::default()
    });
    assert_eq!(rig.state().forget, ForgetStep::Idle);
    assert_eq!(rig.hub.count(REVOKE), 0);
    rig.store.state().delete_error = None;
    rig.ask_forget();
    assert_eq!(
        rig.state(),
        &HubAccountState {
            login: SIGNED_OUT,
            session: rig.state().session,
            dropped: rig.state().dropped,
            ..HubAccountState::default()
        }
    );
    assert_eq!(rig.hub.count(REVOKE), 1);
    assert!(!rig.record().exists());
}

/// 창이 닫힌 사이에 파일을 옮기지 못했다. 까닭은 다시 읽어도 볼 때까지 남고, 본 뒤에 창을 닫으면 사라진다.
#[test]
fn why_the_damaged_file_stayed_is_kept_until_it_is_seen() {
    let mut rig = Rig::damaged_and_stuck();
    rig.service.forget_records(&rig.wake);
    rig.service.window_closed();
    rig.until("the record", |state| state.forget != ForgetStep::Working);
    assert!(rig.file_kept(), "{:?}", rig.state());
    // 새 창이 페이지를 열어 기록을 다시 읽는다.
    for _ in 0..2 {
        rig.open();
        assert_eq!(rig.state().login, DAMAGED);
        assert!(rig.file_kept(), "{:?}", rig.state());
        rig.service.window_closed();
    }
    // 기록을 읽지 못한 동안에는 아직 손상인지 모른다.
    let failed = AccountOpened::Failed("no thread".to_owned());
    let unreadable = AccountOpened::Unusable(RecordsProblem::Unreadable("no access".to_owned()));
    for unknown in [failed, unreadable] {
        rig.answer(Answer::Opened(unknown, None));
        assert!(rig.file_kept(), "{:?}", rig.state());
    }
    rig.open();
    rig.saw();
    assert!(rig.file_kept(), "it stays while it is shown");
    rig.service.window_closed();
    rig.open();
    assert_eq!(rig.state().login, DAMAGED);
    assert_eq!(rig.state().forget, ForgetStep::Idle);
}

/// 다시 읽은 기록이 손상이 아니면 앞서 지우지 못한 까닭은 보지 않았어도 사라진다.
#[test]
fn a_record_that_is_no_longer_damaged_drops_why_it_was_not_forgotten() {
    for (record, items_kept) in [
        (None, false),
        (None, true),
        (Some(r#"{"version": 99}"#), false),
        (Some(r#"{"version": 99}"#), true),
    ] {
        let mut rig = Rig::damaged_and_stuck();
        if items_kept {
            rig.store.state().delete_error = Some(denied());
        }
        rig.ask_forget();
        assert_eq!(rig.file_kept(), !items_kept);
        assert_ne!(rig.state().forget, ForgetStep::Idle);
        std::fs::remove_file(rig.record()).expect("remove");
        if let Some(record) = record {
            rig.write_record(record);
        }
        rig.open();
        assert_ne!(rig.state().login, DAMAGED);
        assert_eq!(rig.state().forget, ForgetStep::Idle);
    }
}

/// 첫 시도가 로그인 항목을 지웠으므로 다시 할 때는 Hub에 요청하지 않는다. 그 결과가 앞서 끊지 못했다는 알림을 지우지
/// 않는다.
#[test]
fn moving_the_file_again_keeps_the_notice_about_the_link() {
    let mut rig = Rig::damaged_and_stuck();
    rig.hub.refuse(REVOKE, 500, "{}");
    rig.ask_forget();
    let told = HubNotices {
        link_left: true,
        items_left: None,
    };
    for _ in 0..2 {
        assert!(rig.file_kept(), "{:?}", rig.state());
        assert_eq!(rig.state().notices, told);
        assert!(rig.store.state().items.is_empty());
        assert_eq!(rig.hub.count(REVOKE), 1);
        rig.ask_forget();
    }
    std::fs::remove_file(rig.backup(1)).expect("remove");
    rig.ask_forget();
    assert_eq!(
        rig.state(),
        &HubAccountState {
            login: SIGNED_OUT,
            session: rig.state().session,
            dropped: rig.state().dropped,
            notices: told,
            ..HubAccountState::default()
        }
    );
    assert_eq!(rig.hub.count(REVOKE), 1);
    assert!(!rig.record().exists());
}

/// 이미 본 연결 알림은 파일을 다시 옮기는 도중에 창을 닫아도 다시 보이지 않는다. 새로 생긴 실패는 볼 때까지 남는다.
#[test]
fn a_seen_notice_stays_seen_while_the_file_is_moved_again() {
    for (moved, answered_first) in [(true, false), (false, false), (false, true)] {
        let mut rig = Rig::damaged_and_stuck();
        rig.hub.refuse(REVOKE, 500, "{}");
        rig.ask_forget();
        assert!(rig.state().notices.link_left && rig.file_kept());
        if moved {
            std::fs::remove_file(rig.backup(1)).expect("remove");
        }
        // 그린 프레임에 다시 지우기를 누르고, 끝나기 전에 창을 닫는다.
        rig.ask(HubAsks {
            saw: Seen::ALL,
            forget_records: true,
            ..HubAsks::default()
        });
        assert_eq!(rig.state().forget, ForgetStep::Working);
        assert!(rig.state().notices.link_left, "it stays while it is shown");
        let done = |state: &HubAccountState| state.forget != ForgetStep::Working;
        if answered_first {
            rig.until("the record", done);
        }
        rig.service.window_closed();
        assert_eq!(rig.state().notices, HubNotices::default());
        rig.until("the record", done);
        rig.open();
        assert_eq!(rig.state().notices, HubNotices::default());
        assert_eq!(rig.file_kept(), !moved);
        assert_eq!(rig.hub.count(REVOKE), 1);
    }
}

/// 파일만 남은 기록을 다시 지우는 일을 맡기지 못했다. 키 저장소가 막은 것이 아니다.
#[test]
fn a_file_that_could_not_be_moved_again_is_not_blamed_on_the_key_store() {
    let failed = || Err(std::io::Error::other("no thread"));
    let mut rig = Rig::damaged_and_stuck();
    rig.service.forget_asked(failed());
    let no_thread = KeyError::Unavailable("no thread".to_owned());
    assert_eq!(rig.state().forget, ForgetStep::ItemsKept(no_thread));
    rig.ask_forget();
    assert!(rig.file_kept(), "{:?}", rig.state());
    rig.service.forget_asked(failed());
    let kept = ForgetStep::FileKept("no thread".to_owned());
    assert_eq!(rig.state().forget, kept);
}

/// 창이 앞의 상태를 보고 누른 것은 그 뒤에 온 결과를 본 것으로 만들거나 닫지 않는다.
#[test]
fn what_was_seen_or_closed_is_not_a_result_that_came_later() {
    // 창이 그린 뒤에 로그아웃이 끝났다.
    let link_left = || {
        Answer::SignOut(SignOutEnd::SignedOut {
            items_left: Some((LeftItems::default(), unavailable())),
            record: RecordWrite::InMemory("read-only".to_owned()),
            link: HubLink::MayRemain,
        })
    };
    let everything = || HubAsks {
        saw: Seen::ALL,
        close_link_notice: true,
        close_items_notice: true,
        close_sign_out_failure: true,
        close_forget_failure: true,
        ..HubAsks::default()
    };
    let late = |rig: &mut Rig, answer| {
        rig.service.answers_tx.send(answer).expect("the service");
        rig.ask(everything());
        rig.service.window_closed();
    };
    let mut rig = Rig::signed_in();
    late(&mut rig, link_left());
    assert!(rig.state().notices.link_left);
    assert!(rig.state().notices.items_left.is_some());
    assert!(rig.state().record_unsaved.is_some());
    // 대조: 그린 뒤에 누르면 사라진다.
    rig.ask(everything());
    assert_eq!(rig.state().notices, HubNotices::default());

    let mut rig = Rig::signed_in();
    late(&mut rig, Answer::SignOut(SignOutEnd::KeyKept(denied())));
    assert_eq!(rig.state().sign_out, SignOutStep::KeyKept(denied()));
    late(&mut rig, Answer::Forgot(ForgetEnd::ItemsKept(denied())));
    assert_eq!(rig.state().forget, ForgetStep::ItemsKept(denied()));
    rig.ask(everything());
    assert_eq!(rig.state().forget, ForgetStep::Idle);

    // 기록 알림을 닫기 전에 이미 기록을 썼다. 그 뒤의 실패는 새 실패라 다시 보인다.
    let opened = |record| {
        Answer::Opened(
            AccountOpened::SignedOut {
                key_store: None,
                left: LeftItems::default(),
                record,
            },
            None,
        )
    };
    let unsaved = || opened(RecordWrite::InMemory("read-only".to_owned()));
    let mut rig = Rig::new();
    rig.answer(unsaved());
    assert!(rig.state().record_unsaved.is_some());
    let written = opened(RecordWrite::Written);
    rig.service.answers_tx.send(written).expect("the service");
    rig.ask(HubAsks {
        close_record_notice: true,
        ..HubAsks::default()
    });
    assert_eq!(rig.state().record_unsaved, None);
    rig.answer(unsaved());
    assert!(rig.state().record_unsaved.is_some());
}

/// 로그인은 성립했는데 어디에 두었는지 읽을 스레드를 띄우지 못했다. "다시 시도"가 같은 로그인을 읽는다.
#[test]
fn a_new_login_that_could_not_be_read_can_be_tried_again() {
    let mut rig = Rig::signed_in();
    let mark = rig.service.login.as_ref().map(Login::mark);
    // 스레드를 띄우지 못한 `read_login`이 남기는 상태다.
    rig.service.state.login = LoginState::Failed("no thread".to_owned());
    rig.open();
    assert_eq!(rig.state().login, stored());
    assert_eq!(rig.service.login.as_ref().map(Login::mark), mark);
    rig.sign_out();
    assert_eq!(rig.state().login, SIGNED_OUT);
    assert_eq!(rig.hub.count(REVOKE), 1);
}

/// 확인하는 동안 기록이 읽히게 되었으면 다시 읽은 것을 보인다.
#[test]
fn a_record_that_reads_again_is_not_forgotten() {
    let mut rig = Rig::signed_in();
    rig.restart();
    let good = std::fs::read_to_string(rig.record()).expect("the record");
    rig.write_record("{ broken");
    rig.open();
    rig.write_record(&good);
    rig.ask_forget();
    assert_eq!(rig.state().login, stored());
    assert_eq!(rig.state().forget, ForgetStep::Idle);
    rig.sign_out();
    assert_eq!(rig.state().login, SIGNED_OUT);
}

/// 답하지 않는 키 저장소는 앱을 멈추지 않는다. 접수한 일이 끝날 때까지만 남은 일로 센다.
#[test]
fn quitting_waits_only_for_work_given_to_the_key_store() {
    let mut rig = Rig::new();
    assert_eq!(rig.service.poll_shutdown(), 0, "never opened");
    let mut rig = {
        rig.service = HubAccount::default();
        rig.connects = use_fakes(&mut rig.service, &rig.hub, &rig.store, rig.home.path());
        rig
    };
    rig.open();
    let (held, release) = rig.store.hold_set();
    let (_, address) = rig.start();
    rig.hub.approve(address.expose());
    held.recv_timeout(WAIT).expect("the key store is asked");
    for _ in 0..3 {
        assert_eq!(rig.service.poll_shutdown(), 1);
    }
    drop(release);
    rig.finish_shutdown();
    assert_eq!(rig.service.poll_shutdown(), 0, "it stays finished");
    // 취소한 로그인은 남지 않는다.
    rig.restart();
    rig.open();
    assert_eq!(rig.state().login, SIGNED_OUT);
    assert!(rig.store.state().items.is_empty());
}

/// 끄기 시작하면 로그인을 그만두고 새 일을 받지 않는다. Hub의 답은 기다리지 않는다.
#[test]
fn quitting_ends_the_sign_in_and_takes_no_new_work() {
    let mut rig = Rig::new();
    rig.open();
    let (_, address) = rig.start();
    rig.service.begin_shutdown();
    let port = fake::query(address.expose(), "redirect_uri");
    let port = url::Url::parse(&port).expect("the callback").port();
    let port = port.expect("a port");
    let end = Instant::now() + WAIT;
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
        assert!(Instant::now() < end, "the sign in still waits");
        tasty_utils::time::sleep(Duration::from_millis(5));
    }
    let asks = HubAsks {
        sign_in: Some(pages()),
        ..HubAsks::default()
    };
    assert!(rig.ask(asks).is_none());
    rig.finish_shutdown();
    assert_eq!(rig.hub.count(TOKEN), 0);

    let mut rig = Rig::signed_in();
    let (held, release) = rig.hub.hold(REVOKE);
    rig.ask_sign_out();
    held.recv_timeout(WAIT).expect("the request");
    rig.finish_shutdown();
    assert_eq!(rig.state().sign_out, SignOutStep::Working);
    drop(release);
}

/// 디버그 빌드의 환경 변수가 테마 목록과 로그인을 같은 Hub로 보낸다. 계정을 만들기만 하고 키 저장소는 부르지 않는다.
#[cfg(debug_assertions)]
#[test]
fn the_debug_address_is_the_one_the_theme_list_uses() {
    let name = "the_debug_address_is_the_one_the_theme_list_uses";
    if rerun_alone(module_path!(), name) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let official = hub_url().expect("an address").to_string();
    let _address = EnvVarGuard::set("TASTY_HUB_ADDRESS", "http://127.0.0.1:4321");
    let hub = hub_url().expect("an address").to_string();
    assert_ne!(hub, official);
    let themes = HubUrl::parse(&HubAddress::official().origin()).expect("an address");
    assert_eq!(hub, themes.to_string());
    assert!(hub.starts_with("http://127.0.0.1:4321"), "{hub}");
    let account = connect().expect("an account");
    assert!(format!("{account:?}").contains("127.0.0.1:4321"));
}

/// 비밀이 찍힐 수 있는 모양: 원문, 바이트 배열, 16진수, Base64, 퍼센트 인코딩.
fn shapes(secret: &str) -> Vec<String> {
    use base64::Engine as _;
    let bytes = secret.as_bytes();
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let list = format!("{bytes:?}");
    // 앞에 붙은 글자의 수에 따라 달라지는 Base64의 세 모양에서 이웃과 섞이지 않는 가운데만 본다.
    let base64 = (0..3).map(|pad| {
        let text = [&vec![b'x'; pad], bytes].concat();
        let text = base64::engine::general_purpose::STANDARD_NO_PAD.encode(text);
        text[4..text.len() - 2].to_owned()
    });
    let plain = [
        secret.to_owned(),
        hex.to_uppercase(),
        hex,
        list.trim_matches(['[', ']']).to_owned(),
        secret.replace('-', "%2D"),
    ];
    plain.into_iter().chain(base64).collect()
}

/// 로그인, 거절, 저장 칸 읽기, 로그아웃 실패, 기록 지우기를 지나도 토큰, 계정의 이름, 코드, 서버의 글, 로그인 주소가 로그와 창에 준 상태와 기록
/// 파일에 없다.
#[test]
fn secrets_stay_out_of_the_log_the_state_and_the_record() {
    let name = "secrets_stay_out_of_the_log_the_state_and_the_record";
    if rerun_alone(module_path!(), name) {
        return;
    }
    let log = GlobalLog::install();
    let mut rig = Rig::new();
    let mut shown = String::new();
    let mut secrets = shapes(SECRET);
    rig.open();
    let (_, address) = rig.start();
    shown += &format!("{:?}", rig.state());
    secrets.extend(shapes(&fake::query(address.expose(), "state")));
    let server = format!(r#"{{"error":"invalid_grant","error_description":"{SECRET}"}}"#);
    rig.hub.refuse(TOKEN, 400, &server);
    rig.hub.approve(address.expose());
    rig.until("the refusal", |state| {
        matches!(state.sign_in, SignInState::Ended(_))
    });
    shown += &format!("{:?}", rig.state());

    // 계정의 표시 이름도 창의 계정 줄에만 있어야 한다.
    secrets.extend(shapes(stored::NAME));
    let mut rig = Rig::signed_in();
    rig.listed();
    shown += &format!("{:?}", rig.state());
    let profile = rig.state().profile.clone().expect("a profile");
    assert_eq!(profile.display_name.as_deref(), Some(stored::NAME));
    rig.hub.refuse(fake::OVERVIEW, 500, &server);
    rig.ask(HubAsks {
        refresh: true,
        ..HubAsks::default()
    });
    rig.until("the failure", |state| {
        matches!(state.slots, SlotsState::Failed(_))
    });
    shown += &format!("{:?}", rig.state());
    rig.store.state().delete_error = Some(denied());
    rig.sign_out();
    shown += &format!("{:?}", rig.state());
    let record = std::fs::read_to_string(rig.record()).expect("the record");
    rig.store.state().delete_error = None;
    rig.hub.refuse(REVOKE, 500, &server);
    rig.sign_out();
    shown += &format!("{:?}", rig.state());
    // 비밀이 실제로 이 길을 지났다.
    rig.restart();
    rig.open();
    rig.sign_in();
    let item = rig.store.state().items[&Item::Login].clone();
    assert!(String::from_utf8_lossy(&item).contains(SECRET));

    let log = log.text();
    for (what, text, harmless) in [
        ("log", &log, "Tasty Hub"),
        ("state", &shown, "the key store refused"),
        ("record", &record, "login_item"),
    ] {
        assert!(text.contains(harmless), "{what} was not collected: {text}");
        let found: Vec<_> = secrets.iter().filter(|s| text.contains(*s)).collect();
        assert!(found.is_empty(), "{what}: {found:?}");
    }
}

/// 이 프로세스의 모든 스레드가 남긴 로그. 혼자 도는 시험에서만 쓴다.
#[derive(Clone, Default)]
pub(crate) struct GlobalLog(Arc<std::sync::Mutex<Vec<u8>>>);

impl GlobalLog {
    pub(crate) fn install() -> Self {
        let log = Self::default();
        let sink = log.clone();
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(move || sink.clone())
            .init();
        log
    }

    pub(crate) fn text(&self) -> String {
        String::from_utf8(self.0.lock().expect("the log").clone()).expect("text")
    }
}

impl std::io::Write for GlobalLog {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("the log").extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
