//! 가짜 Hub와 가짜 키 저장소로 앱의 로그인 서비스를 잰다.

pub(crate) mod fake;
#[cfg(target_os = "linux")]
mod window_tests;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use tasty_hub_account::{Item, LeftItems, Pages};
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

struct Rig {
    hub: FakeHub,
    store: FakeStore,
    home: tempfile::TempDir,
    service: HubAccount,
    connects: Arc<AtomicUsize>,
    wakes: Arc<AtomicUsize>,
    wake: Wake,
}

impl Rig {
    fn new() -> Self {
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
        }
    }

    /// 로그인된 기기.
    fn signed_in() -> Self {
        let mut rig = Self::new();
        rig.open();
        rig.sign_in();
        rig
    }

    fn ask(&mut self, asks: HubAsks) -> Option<(u64, PrivateUri)> {
        self.service.serve(asks, &self.wake)
    }

    fn state(&self) -> &HubAccountState {
        self.service.state()
    }

    /// 메인 루프처럼 결과를 거두며 조건을 기다린다.
    fn until(&mut self, what: &str, done: impl Fn(&HubAccountState) -> bool) {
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

    fn open(&mut self) {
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

    fn sign_in(&mut self) {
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

    fn sign_out(&mut self) {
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

    fn saw(&mut self) {
        self.ask(HubAsks {
            saw_notices: true,
            ..HubAsks::default()
        });
    }

    /// 크레이트가 준 것처럼 결과를 넣고 거둔다.
    fn answer(&mut self, answer: Answer) {
        self.service.answers_tx.send(answer).expect("the service");
        self.service.poll(&self.wake);
    }

    /// 접수한 일을 마치고 끈 뒤 다시 켠다.
    fn restart(&mut self) {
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

    fn record(&self) -> std::path::PathBuf {
        self.home.path().join_local(RECORD)
    }

    fn write_record(&self, text: &str) {
        std::fs::write(self.record(), text).expect("the record");
    }
}

const SIGNED_OUT: LoginState = LoginState::SignedOut { key_store: None };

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
                browser_failed: false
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
    let waiting = |browser_failed| SignInState::Waiting {
        address: new.clone(),
        browser_failed,
    };
    assert_eq!(rig.state().sign_in, waiting(false));
    rig.service.browser_answered(first, false);
    assert_eq!(rig.state().sign_in, waiting(false), "an old browser");
    rig.service.browser_answered(second, false);
    assert_eq!(rig.state().sign_in, waiting(true));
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
    let (held, release) = rig.hub.hold_revoke();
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
    let (left, error) = rig.state().notices.items_left.clone().expect("items");
    assert!(left.login);
    assert_eq!(error, unavailable());
    assert!(!rig.state().notices.link_left);
    // 닫은 알림만 사라진다.
    let both = HubNotices {
        link_left: true,
        items_left: Some((left, error.clone())),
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
    rig.answer(Answer::Opened(AccountOpened::SignedOut {
        key_store: None,
        left: key,
        record: RecordWrite::Written,
    }));
    assert_eq!(rig.state().notices.items_left, Some((key, error)));
    // 저장소가 돌아오면 여는 것이 모두 지운다.
    rig.store.state().open_error = None;
    rig.open();
    assert_eq!(rig.state().notices.items_left, None);
    assert!(!rig.store.state().items.contains_key(&Item::Login));
    // 여는 것만으로 새로 알리지 않는다.
    rig.answer(Answer::Opened(AccountOpened::SignedOut {
        key_store: None,
        left: key,
        record: RecordWrite::Written,
    }));
    assert_eq!(rig.state().notices.items_left, None);
}

/// 로그아웃한 것을 기록에 쓰지 못하면 까닭을 알린다. 닫은 뒤에는 한 번 쓰고 나서 또 실패할 때만 다시 알린다.
#[test]
fn a_record_that_was_not_written_is_told_until_it_is_written() {
    let mut rig = Rig::signed_in();
    let good = std::fs::read(rig.record()).expect("the record");
    let block = |rig: &Rig| {
        if rig.record().exists() {
            std::fs::remove_file(rig.record()).expect("remove");
        }
        std::fs::create_dir(rig.record()).expect("a folder in its place");
    };
    block(&rig);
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
    block(&rig);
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
        items_left: Some((LeftItems::default(), unavailable())),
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

/// 손상된 기록만 지운다. 지우지 못한 까닭과 옮기지 못한 까닭은 따로 남는다.
#[test]
fn only_a_damaged_record_can_be_forgotten() {
    let mut rig = Rig::signed_in();
    rig.restart();
    let unusable = |problem| LoginState::Unusable {
        problem,
        file_kept: None,
    };
    let newer = r#"{"version": 99}"#;
    rig.write_record(newer);
    rig.open();
    assert_eq!(rig.state().login, unusable(RecordsProblem::Newer));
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
    assert_eq!(rig.state().login, unusable(RecordsProblem::Damaged));
    // 이 상태에서는 로그인을 시작하지 않는다.
    let asks = HubAsks {
        sign_in: Some(pages()),
        ..HubAsks::default()
    };
    assert!(rig.ask(asks).is_none());
    rig.store.state().delete_error = Some(denied());
    rig.ask_forget();
    assert_eq!(rig.state().forget, ForgetStep::ItemsKept(denied()));
    assert_eq!(rig.state().login, unusable(RecordsProblem::Damaged));
    rig.service.window_closed();
    assert_eq!(rig.state().forget, ForgetStep::ItemsKept(denied()));
    rig.ask(HubAsks {
        close_forget_failure: true,
        ..HubAsks::default()
    });
    assert_eq!(rig.state().forget, ForgetStep::Idle);
    assert_eq!(rig.hub.count(REVOKE), 0);
    let kept = Some("in use".to_owned());
    rig.answer(Answer::Forgot(ForgetEnd::Forgotten {
        link: HubLink::MayRemain,
        file_kept: kept.clone(),
    }));
    assert!(rig.state().notices.link_left);
    let damaged = LoginState::Unusable {
        problem: RecordsProblem::Damaged,
        file_kept: kept,
    };
    assert_eq!(rig.state().login, damaged);
    rig.store.state().delete_error = None;
    rig.ask_forget();
    assert_eq!(
        rig.state(),
        &HubAccountState {
            login: SIGNED_OUT,
            ..HubAccountState::default()
        }
    );
    assert_eq!(rig.hub.count(REVOKE), 1);
    assert!(!rig.record().exists());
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
    let (held, release) = rig.hub.hold_revoke();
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

/// 로그인, 거절, 로그아웃 실패, 기록 지우기를 지나도 토큰, 코드, 서버의 글, 로그인 주소가 로그와 창에 준 상태와 기록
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

    let mut rig = Rig::signed_in();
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
