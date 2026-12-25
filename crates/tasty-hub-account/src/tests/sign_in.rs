//! 로그인이 끝나는 길. 브라우저 대신 가짜 Hub가 콜백 주소를 연다.

use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use crate::tests::api::{
    AccountOpened, CancelReason, Item, Login, Pages, SIGN_IN_LIMIT, SignIn, SignInFailure,
    SignInOptions, Storage,
};
use crate::tests::hub::{FakeHub, Next, OVERVIEW, REVOKE, TOKEN};
use crate::tests::support::*;
use tasty_account_hub::{DeviceName, Uuid};

pub const WAIT: Duration = Duration::from_secs(20);

pub type Ended = Receiver<Result<Login, SignInFailure>>;

pub fn options() -> SignInOptions {
    SignInOptions {
        pages: Pages {
            done: "<p>page-done".to_owned(),
            denied: "<p>page-denied".to_owned(),
            failed: "<p>page-failed".to_owned(),
        },
        account: None,
        limit: SIGN_IN_LIMIT,
    }
}

pub fn start(device: &Device, options: SignInOptions) -> (SignIn, Ended) {
    let (sender, ended) = mpsc::channel();
    let done = move |result| sender.send(result).expect("the test waits");
    let sign_in = device.account.sign_in(options, done).expect("a port");
    (sign_in, ended)
}

/// 이 기기에서 `account`로 로그인한다.
pub fn sign_in(device: &Device, hub: &FakeHub, id: Uuid) -> Login {
    let (sign_in, ended) = start(device, options());
    let page = hub.approve(sign_in.url().expose(), id);
    let login = ended.recv_timeout(WAIT).expect("an end").expect("a login");
    assert_eq!(page.join().expect("the browser"), "<p>page-done");
    login
}

pub fn open(device: &Device) -> AccountOpened {
    let (sender, opened) = mpsc::channel();
    let done = move |result| sender.send(result).expect("the test waits");
    device.account.open(done).expect("a thread");
    opened.recv_timeout(WAIT).expect("an answer")
}

pub fn opened_login(device: &Device) -> Login {
    match open(device) {
        AccountOpened::SignedIn { login, .. } => login,
        other => panic!("not signed in: {other:?}"),
    }
}

pub fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + WAIT;
    while !done() {
        assert!(Instant::now() < end, "{what}");
        tasty_utils::time::sleep(Duration::from_millis(5));
    }
}

/// 브라우저의 답을 받는 주소.
fn callback(sign_in: &SignIn) -> SocketAddr {
    let address = url::Url::parse(sign_in.url().expose()).expect("an address");
    let redirect = address
        .query_pairs()
        .find(|(name, _)| name == "redirect_uri");
    let redirect = url::Url::parse(&redirect.expect("a callback").1).expect("an address");
    let port = redirect.port().expect("a port");
    SocketAddr::from((Ipv4Addr::LOCALHOST, port))
}

fn failure(ended: &Ended) -> SignInFailure {
    ended
        .recv_timeout(WAIT)
        .expect("an end")
        .expect_err("no login")
}

/// 이 컴퓨터에 아무것도 남지 않았고 `done`은 한 번만 불렸다.
fn assert_nothing_kept(device: &Device, ended: &Ended) {
    assert!(ended.try_recv().is_err());
    assert!(!device.has(Item::Login));
    device.assert_signed_out();
}

const REASONS: [CancelReason; 4] = [
    CancelReason::User,
    CancelReason::Timeout,
    CancelReason::Closed,
    CancelReason::Replaced,
];

/// `reason`으로 끝낸다. 다시 로그인을 눌러 바뀐 것이면 새 시도를 돌려준다.
fn end_by(device: &Device, sign_in: &SignIn, reason: CancelReason) -> Option<(SignIn, Ended)> {
    if reason == CancelReason::Replaced {
        return Some(start(device, options()));
    }
    assert!(sign_in.cancel(reason));
    assert!(!sign_in.cancel(CancelReason::User), "it is over");
    None
}

#[test]
fn an_approved_login_is_kept_and_resumed() {
    let hub = FakeHub::start();
    let mut device = Device::at(&hub.url);
    let name = DeviceName::new("desk").expect("a name");
    let written = device.local.set_device_name(Some(name)).wait();
    written.expect("worker").expect("records");
    // 성립하는 동안 브라우저는 아직 페이지를 받지 못했다.
    let (sign_in, ended) = start(&device, options());
    let (at_store, stored) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    device.before(Op::Set, Item::Login, move || {
        at_store.send(()).expect("the test waits");
        released.recv().expect("released");
    });
    let page = hub.approve(sign_in.url().expose(), account(1));
    stored.recv_timeout(WAIT).expect("the item is written");
    assert!(!page.is_finished());
    assert!(ended.try_recv().is_err());
    release.send(()).expect("the worker waits");
    let login = ended.recv_timeout(WAIT).expect("an end").expect("a login");
    assert_eq!(page.join().expect("the browser"), "<p>page-done");
    assert_eq!(login.mark(), sign_in.mark());
    assert_eq!(login.account(), account(1));
    let storage = device.local.storage(login.mark()).wait();
    assert_eq!(storage, Ok(Ok(Storage::System)));
    assert_eq!((hub.count(TOKEN), hub.count(REVOKE)), (1, 0));
    let sent = hub.state().requests[0].field("device_name");
    assert_eq!(sent.as_deref(), Some("desk"));
    // 성립한 뒤의 취소는 듣지 않는다.
    assert!(!sign_in.cancel(CancelReason::User));
    assert!(ended.try_recv().is_err());

    device.restart();
    let resumed = opened_login(&device);
    assert_eq!(resumed.mark(), login.mark());
    // 읽기만 했으므로 Hub에는 아직 요청하지 않았다.
    assert_eq!(hub.state().requests.len(), 1);
}

/// 규칙에 맞지 않는 저장된 이름은 보내지 않는다.
#[test]
fn a_stored_name_that_is_not_allowed_is_not_sent() {
    let hub = FakeHub::start();
    let device = Device::at(&hub.url);
    let record = r#"{"version":1,"device_name":"a\u202eb","hubs":{}}"#;
    std::fs::write(device.record(), record).expect("write");
    sign_in(&device, &hub, account(1));
    assert_eq!(hub.state().requests[0].field("device_name"), None);
}

#[test]
fn a_login_canceled_before_the_answer_leaves_nothing() {
    for reason in REASONS {
        let hub = FakeHub::start();
        let device = Device::at(&hub.url);
        let (sign_in, ended) = start(&device, options());
        let newer = end_by(&device, &sign_in, reason);
        // 까닭은 기다리지 않고 바로 온다.
        assert_eq!(
            ended.try_recv().map(|r| r.err()),
            Ok(Some(SignInFailure::Canceled(reason)))
        );
        assert_nothing_kept(&device, &ended);
        assert_eq!(hub.state().requests.len(), 0);
        let port = callback(&sign_in);
        until("the port is closed", || TcpStream::connect(port).is_err());
        let (sign_in, ended) = newer.unwrap_or_else(|| start(&device, options()));
        hub.approve(sign_in.url().expose(), account(1));
        ended.recv_timeout(WAIT).expect("an end").expect("a login");
    }
}

#[test]
fn a_login_ends_by_itself_after_its_time() {
    let hub = FakeHub::start();
    let device = Device::at(&hub.url);
    let limit = Duration::from_millis(50);
    let (_, ended) = start(&device, SignInOptions { limit, ..options() });
    let timeout = SignInFailure::Canceled(CancelReason::Timeout);
    assert_eq!(failure(&ended), timeout);
    assert_nothing_kept(&device, &ended);
    // 교환이 늦어질 때도 끝낸다. 받은 토큰은 폐기한다.
    let (held, release) = hub.hold(TOKEN);
    let limit = Duration::from_secs(2);
    let (sign_in, ended) = start(&device, SignInOptions { limit, ..options() });
    let page = hub.approve(sign_in.url().expose(), account(1));
    held.recv_timeout(WAIT).expect("the exchange");
    assert_eq!(failure(&ended), timeout);
    release.send(()).expect("the hub waits");
    assert_eq!(page.join().expect("the browser"), "<p>page-failed");
    until("the tokens are revoked", || hub.connected() == 0);
}

/// 토큰을 받는 동안의 취소. 화면은 바로 알고, 받은 토큰은 폐기한다.
#[test]
fn a_login_canceled_during_the_exchange_gives_the_tokens_back() {
    for reason in REASONS {
        let hub = FakeHub::start();
        let device = Device::at(&hub.url);
        let (held, release) = hub.hold(TOKEN);
        let (sign_in, ended) = start(&device, options());
        let page = hub.approve(sign_in.url().expose(), account(1));
        held.recv_timeout(WAIT).expect("the exchange");
        let newer = end_by(&device, &sign_in, reason);
        assert_eq!(
            ended.try_recv().map(|r| r.err()),
            Ok(Some(SignInFailure::Canceled(reason)))
        );
        assert_eq!((hub.connected(), hub.count(REVOKE)), (1, 0));
        release.send(()).expect("the hub waits");
        assert_eq!(page.join().expect("the browser"), "<p>page-failed");
        until("the tokens are revoked", || hub.connected() == 0);
        assert_eq!((hub.count(TOKEN), hub.count(REVOKE)), (1, 1));
        assert_eq!(device.calls(), []);
        assert_nothing_kept(&device, &ended);
        if let Some((sign_in, ended)) = newer {
            hub.approve(sign_in.url().expose(), account(2));
            let login = ended.recv_timeout(WAIT).expect("an end").expect("a login");
            assert_eq!(login.account(), account(2));
        }
    }
}

/// 키 저장소에 쓰는 동안의 취소. 쓴 항목을 지우고 토큰을 폐기한다.
#[test]
fn a_login_canceled_while_it_is_stored_is_removed() {
    for reason in REASONS {
        let hub = FakeHub::start();
        let device = Device::at(&hub.url);
        let (sign_in, ended) = start(&device, options());
        let canceled = sign_in.clone();
        let (at_store, stored) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        device.before(Op::Set, Item::Login, move || {
            at_store.send(()).expect("the test waits");
            released.recv().expect("released");
        });
        let page = hub.approve(sign_in.url().expose(), account(1));
        stored.recv_timeout(WAIT).expect("the item is written");
        // 교체는 새 시도의 시작이 앞 시도를 끝낸다.
        let newer = end_by(&device, &canceled, reason);
        release.send(()).expect("the worker waits");
        assert_eq!(failure(&ended), SignInFailure::Canceled(reason));
        assert_eq!(page.join().expect("the browser"), "<p>page-failed");
        until("the tokens are revoked", || hub.connected() == 0);
        assert_eq!(device.calls().last(), Some(&(Op::Delete, Item::Login)));
        assert_nothing_kept(&device, &ended);
        if let Some((sign_in, ended)) = newer {
            hub.approve(sign_in.url().expose(), account(2));
            let login = ended.recv_timeout(WAIT).expect("an end").expect("a login");
            assert_eq!(login.account(), account(2));
        }
    }
}

#[test]
fn a_refused_login_ends_with_its_page() {
    for (error, expected, html) in [
        ("access_denied", SignInFailure::Denied, "<p>page-denied"),
        ("server_error", SignInFailure::Failed, "<p>page-failed"),
    ] {
        let hub = FakeHub::start();
        let device = Device::at(&hub.url);
        let (sign_in, ended) = start(&device, options());
        let page = hub.refuse(sign_in.url().expose(), error);
        assert_eq!(failure(&ended), expected);
        assert_eq!(page.join().expect("the browser"), html);
        assert_nothing_kept(&device, &ended);
        assert_eq!(hub.state().requests.len(), 0);
    }
}

/// 정해 둔 계정이 아니면 이 컴퓨터에 두지 않고 폐기한다. 그 계정으로는 아무것도 요청하지 않는다.
#[test]
fn a_login_of_another_account_is_given_back() {
    let hub = FakeHub::start();
    let device = Device::at(&hub.url);
    let only = |id| SignInOptions {
        account: Some(id),
        ..options()
    };
    let (sign_in, ended) = start(&device, only(account(1)));
    let page = hub.approve(sign_in.url().expose(), account(2));
    assert_eq!(failure(&ended), SignInFailure::OtherAccount);
    assert_eq!(page.join().expect("the browser"), "<p>page-failed");
    until("the tokens are revoked", || hub.connected() == 0);
    assert_eq!((hub.count(TOKEN), hub.count(REVOKE)), (1, 1));
    assert_eq!(hub.count(OVERVIEW), 0);
    assert_eq!(device.calls(), []);
    assert_nothing_kept(&device, &ended);
    // 대조: 정해 둔 계정이면 로그인한다.
    let (sign_in, ended) = start(&device, only(account(1)));
    hub.approve(sign_in.url().expose(), account(1));
    ended.recv_timeout(WAIT).expect("an end").expect("a login");
}

#[test]
fn a_failed_exchange_ends_the_login() {
    let refuse = |status, body: &str| Next::Refuse(status, None, body.to_owned());
    let cases = [
        refuse(429, ""),
        refuse(500, ""),
        refuse(400, r#"{"error":"invalid_grant"}"#),
        refuse(200, "{}"),
        Next::LoseAnswer,
    ];
    for next in cases {
        let hub = FakeHub::start();
        let device = Device::at(&hub.url);
        hub.next(TOKEN, next);
        let (sign_in, ended) = start(&device, options());
        let page = hub.approve(sign_in.url().expose(), account(1));
        assert_eq!(failure(&ended), SignInFailure::Failed);
        assert_eq!(page.join().expect("the browser"), "<p>page-failed");
        assert_nothing_kept(&device, &ended);
        assert_eq!((hub.count(TOKEN), hub.count(REVOKE)), (1, 0));
        // 끝난 시도는 취소할 것이 없다.
        assert!(!sign_in.cancel(CancelReason::User));
    }
}

/// 기록 파일을 쓸 수 없는 기기에서는 토큰을 받지 않는다.
#[test]
fn an_unusable_record_ends_the_login_before_the_exchange() {
    let hub = FakeHub::start();
    let device = Device::at(&hub.url);
    std::fs::write(device.record(), "{").expect("write");
    let (sign_in, ended) = start(&device, options());
    let page = hub.approve(sign_in.url().expose(), account(1));
    assert_eq!(failure(&ended), SignInFailure::Failed);
    assert_eq!(page.join().expect("the browser"), "<p>page-failed");
    assert_eq!(hub.state().requests.len(), 0);
}

/// 앱을 끌 때 진행 중인 로그인을 기다리지 않는다.
#[test]
fn closing_the_app_does_not_wait_for_a_login() {
    let hub = FakeHub::start();
    let device = Device::at(&hub.url);
    let (held, release) = hub.hold(TOKEN);
    let (sign_in, ended) = start(&device, options());
    hub.approve(sign_in.url().expose(), account(1));
    held.recv_timeout(WAIT).expect("the exchange");
    let started = Instant::now();
    sign_in.cancel(CancelReason::Closed);
    let flushed = device.local.flush().wait_for(Duration::from_secs(5));
    assert_eq!(flushed, Some(Ok(())));
    drop((device, sign_in, ended));
    assert!(started.elapsed() < Duration::from_secs(5));
    drop(release);
}
