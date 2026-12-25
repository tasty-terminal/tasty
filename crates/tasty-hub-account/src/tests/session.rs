//! 성립한 로그인의 요청, 토큰 갱신, 만료, 로그아웃, 기록 지우기.

use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use crate::tests::api::{
    AccountOpened, CancelReason, ForgetEnd, HubLink, Item, LeftItems, Login, ReadError,
    RecordWrite, RecordsProblem, RequestError, RequestFailure, SignInFailure, SignInOptions,
    SignOutEnd, Snapshot, Storage,
};
use crate::tests::forget::fill_backups;
use crate::tests::hub::{FakeHub, Next, OVERVIEW, REVOKE, TOKEN};
use crate::tests::sign_in::{WAIT, open, opened_login, options, sign_in, start, until};
use crate::tests::support::*;
use tasty_account_hub::NextStep;

/// 켠 뒤에는 데이터 키를 저장한 적이 없어도, 저장소가 확인해 주기 전까지 남았을 수 있다고 본다.
const BOTH: LeftItems = LeftItems {
    login: true,
    key: true,
    key_unmarked: false,
};

type Overview = Result<Snapshot, ReadError>;

fn ask(login: &Login) -> Receiver<Overview> {
    let (sender, answer) = mpsc::channel();
    login.read(Vec::new(), move |result| {
        sender.send(result).expect("the test waits")
    });
    answer
}

fn overview(login: &Login) -> Overview {
    ask(login).recv_timeout(WAIT).expect("an answer")
}

/// 읽지 못한 까닭이 요청의 실패인 것.
fn failure(answer: Overview) -> RequestError {
    match answer {
        Err(ReadError::Request(error)) => error,
        other => panic!("not a failed request: {other:?}"),
    }
}

fn begin_sign_out(device: &Device, login: &Login) -> Receiver<SignOutEnd> {
    let (sender, ended) = mpsc::channel();
    let done = move |end| sender.send(end).expect("the test waits");
    device.account.sign_out(login, done).expect("a thread");
    ended
}

fn sign_out(device: &Device, login: &Login) -> SignOutEnd {
    let ended = begin_sign_out(device, login);
    ended.recv_timeout(WAIT).expect("an end")
}

fn signed_out(link: HubLink) -> SignOutEnd {
    SignOutEnd::SignedOut {
        items_left: None,
        record: RecordWrite::Written,
        link,
    }
}

fn login_kept() -> SignOutEnd {
    SignOutEnd::LoginKept {
        error: denied(),
        record: RecordWrite::Written,
    }
}

fn setup() -> (FakeHub, Device, Login) {
    let hub = FakeHub::start();
    let device = Device::at(&hub.url);
    let login = sign_in(&device, &hub, account(1));
    (hub, device, login)
}

#[test]
fn a_resumed_login_refreshes_once_and_keeps_the_new_token() {
    let (hub, mut device, _) = setup();
    device.restart();
    // 여러 번 열어도 세션은 하나다. 둘이면 옛 토큰을 보내게 된다.
    let logins = [opened_login(&device), opened_login(&device)];
    for login in &logins {
        assert_eq!(
            overview(login).expect("an overview").account_id(),
            account(1)
        );
    }
    assert_eq!((hub.count(TOKEN), hub.count(OVERVIEW)), (2, 2));
    let stored = device.signed_in().refresh_token;
    let sent = hub.state().requests[1].field("refresh_token");
    assert_ne!(Some(stored.expose()), sent.as_deref());
    device.restart();
    overview(&opened_login(&device)).expect("the new token works");
}

/// 로그인한 뒤에 여는 것도 같은 세션이다.
#[test]
fn opening_after_a_login_gives_the_same_session() {
    let (hub, device, login) = setup();
    hub.expire_access();
    overview(&opened_login(&device)).expect("an overview");
    overview(&login).expect("an overview");
    assert_eq!(hub.count(TOKEN), 2);
}

#[test]
fn an_expired_login_is_signed_out_on_this_device() {
    let (hub, mut device, login) = setup();
    hub.end_all();
    let expired = failure(overview(&login));
    assert_eq!(expired.failure, RequestFailure::LoginRequired);
    assert_eq!(expired.next_step, NextStep::LogIn);
    assert!(!device.has(Item::Login));
    assert!(matches!(
        open(&device),
        AccountOpened::SignedOut {
            key_store: None,
            ..
        }
    ));
    assert_eq!(sign_out(&device, &login), signed_out(HubLink::Ended));
    assert_eq!(sign_out(&device, &login), SignOutEnd::AlreadyOut);
    let again = sign_in(&device, &hub, account(1));
    overview(&again).expect("an overview");
    device.restart();
    assert_eq!(opened_login(&device).mark(), again.mark());
}

/// 갱신의 답을 잃으면 사용자의 조작 없이 한 번 더 한다. 라이브러리는 한 번의 갱신에서 두 번까지 보낸다.
#[test]
fn a_refresh_without_an_answer_is_made_once_more() {
    let (hub, _device, login) = setup();
    hub.expire_access();
    hub.next(TOKEN, Next::LoseAnswer);
    hub.next(TOKEN, Next::LoseAnswer);
    let before = hub.count(TOKEN);
    overview(&login).expect("the third sending works");
    assert_eq!(hub.count(TOKEN) - before, 3);

    // 계속 답이 없으면 한 번 더 한 뒤에 그만둔다.
    hub.expire_access();
    for _ in 0..8 {
        hub.next(TOKEN, Next::LoseAnswer);
    }
    let before = hub.count(TOKEN);
    let error = failure(overview(&login));
    assert!(
        matches!(error.failure, RequestFailure::Refresh { .. }),
        "{error:?}"
    );
    assert_eq!(hub.count(TOKEN) - before, 4);
}

/// Hub가 기다리라고 했거나 토큰을 바꾸지 않은 것이 분명하면 스스로 다시 보내지 않는다.
#[test]
fn a_refresh_is_not_repeated_when_the_hub_asks_to_wait() {
    for (status, wait, sent) in [(503, Some(30), 1), (429, None, 1), (503, None, 2)] {
        let (hub, _device, login) = setup();
        hub.expire_access();
        for _ in 0..4 {
            hub.next(TOKEN, Next::Refuse(status, wait, String::new()));
        }
        let before = hub.count(TOKEN);
        let error = failure(overview(&login));
        assert!(
            matches!(error.failure, RequestFailure::Refresh { .. }),
            "{error:?}"
        );
        assert_eq!(hub.count(TOKEN) - before, sent, "{status} {wait:?}");
    }
}

/// 키 저장소가 없는 기기에서도 로그인, 끄기, 로그아웃, 다시 로그인이 모두 된다.
#[test]
fn a_device_without_a_key_store_can_always_sign_in_again() {
    let hub = FakeHub::start();
    let mut device = Device::at(&hub.url);
    device.store.state().open_error = Some(unavailable());
    for signs_out in [false, true, false] {
        let login = sign_in(&device, &hub, account(1));
        let storage = device.local.storage(login.mark()).wait();
        let memory = Storage::MemoryNoKeyStore(unavailable());
        assert_eq!(storage, Ok(Ok(memory)));
        overview(&login).expect("an overview");
        if signs_out {
            assert_eq!(sign_out(&device, &login), signed_out(HubLink::Ended));
        }
        device.restart();
        assert!(matches!(open(&device), AccountOpened::SignedOut { .. }));
    }
}

#[test]
fn signing_out_tells_the_hub_only_after_this_device() {
    // 지우지 못하면 Hub에 알리지 않고 로그인은 그대로다.
    let (hub, device, login) = setup();
    for (item, expected) in [
        (Item::DataKey, SignOutEnd::KeyKept(denied())),
        (Item::Login, login_kept()),
    ] {
        if item == Item::DataKey {
            let key = crate::tests::data_key::store_key(&device, login.mark(), 1, 7);
            assert_eq!(key, Storage::System);
        }
        device.fail(Op::Delete, item, denied());
        assert_eq!(sign_out(&device, &login), expected);
        assert_eq!((hub.count(REVOKE), hub.connected()), (0, 1));
        overview(&login).expect("still signed in");
        device.heal();
    }
    // 답이 오기 전에 이 컴퓨터의 것은 이미 지워져 있다.
    let (held, release) = hub.hold(REVOKE);
    let ended = begin_sign_out(&device, &login);
    held.recv_timeout(WAIT).expect("the revocation");
    assert!(!device.has(Item::Login));
    device.assert_signed_out();
    release.send(()).expect("the hub waits");
    let end = ended.recv_timeout(WAIT).expect("an end");
    assert_eq!(end, signed_out(HubLink::Ended));
    assert_eq!((hub.count(REVOKE), hub.connected()), (1, 0));
    assert_eq!(sign_out(&device, &login), SignOutEnd::AlreadyOut);

    // Hub가 실패해도 이 컴퓨터에서는 로그아웃한다.
    let (hub, device, login) = setup();
    hub.next(REVOKE, Next::Refuse(500, None, String::new()));
    assert_eq!(sign_out(&device, &login), signed_out(HubLink::MayRemain));
    device.assert_signed_out();
}

/// 두 번 눌러도 폐기 요청은 하나다.
#[test]
fn signing_out_twice_tells_the_hub_once() {
    let (hub, device, login) = setup();
    let ends = [(); 2].map(|()| begin_sign_out(&device, &login));
    let mut ends = ends.map(|ended| ended.recv_timeout(WAIT).expect("an end"));
    ends.sort_by_key(|end| *end == SignOutEnd::AlreadyOut);
    assert_eq!(ends, [signed_out(HubLink::Ended), SignOutEnd::AlreadyOut]);
    assert_eq!(hub.count(REVOKE), 1);
}

/// 답하지 않는 Hub는 5초만 기다린다. 기록을 지울 때도 같다.
#[test]
fn a_silent_hub_does_not_hold_the_sign_out() {
    let (hub, device, login) = setup();
    let (_held, _release) = hub.hold(REVOKE);
    let (other, _keep_hold) = {
        let (hub, device, _) = setup();
        std::fs::write(device.record(), "{").expect("write");
        let device = Device::at_from_disk(&hub.url, &device.disk());
        let keep = hub.hold(REVOKE);
        (device, (hub, keep))
    };
    let started = Instant::now();
    let forgetting = begin_forget(&other);
    assert_eq!(sign_out(&device, &login), signed_out(HubLink::MayRemain));
    let forgotten = forgetting.recv_timeout(WAIT).expect("an end");
    assert!(
        matches!(
            forgotten,
            ForgetEnd::Forgotten {
                link: Some(HubLink::MayRemain),
                file_kept: None
            }
        ),
        "{forgotten:?}"
    );
    let took = started.elapsed();
    assert!(took >= Duration::from_millis(4900), "{took:?}");
    assert!(took < Duration::from_secs(10), "{took:?}");
    device.assert_signed_out();
}

/// 요청이 답을 기다리는 중에도 로그아웃한다. 늦게 온 결과는 주지 않는다.
#[test]
fn signing_out_does_not_wait_for_a_request() {
    for (signs_out, login_stays) in [(true, false), (true, true), (false, false)] {
        let (hub, device, login) = setup();
        let (held, release) = hub.hold(OVERVIEW);
        let answer = ask(&login);
        let waiting = ask(&login);
        held.recv_timeout(WAIT).expect("the request");
        if login_stays {
            device.fail(Op::Delete, Item::Login, denied());
        }
        if signs_out {
            let expected = match login_stays {
                true => login_kept(),
                false => signed_out(HubLink::Ended),
            };
            assert_eq!(sign_out(&device, &login), expected);
        }
        release.send(()).expect("the hub waits");
        // 버린 결과도 버렸다고 알린다.
        for answer in [answer, waiting] {
            let given = answer.recv_timeout(WAIT).expect("an answer");
            assert_eq!(given.is_ok(), !signs_out, "{given:?}");
            if let Err(error) = given {
                assert_eq!(error, ReadError::Dropped);
            }
        }
        // 기다리던 둘째 요청은 보내지도 않는다.
        assert_eq!(hub.count(OVERVIEW), if signs_out { 1 } else { 2 });
        if login_stays {
            // 로그인은 그대로라 새 요청은 된다.
            overview(&login).expect("an overview");
        }
    }
}

/// A의 갱신이 답을 기다리는 동안 로그아웃하고 B로 로그인했다. 늦게 온 A의 토큰은 B를 건드리지 않고 폐기된다.
#[test]
fn a_late_refresh_does_not_touch_the_next_login() {
    let (hub, device, a) = setup();
    hub.expire_access();
    let (held, release) = hub.hold(TOKEN);
    let answer = ask(&a);
    held.recv_timeout(WAIT).expect("the refresh");
    let ended = begin_sign_out(&device, &a);
    until("this device is signed out", || !device.has(Item::Login));
    let b = sign_in(&device, &hub, account(2));
    let stored = device.store.state().items[&Item::Login].clone();
    release.send(()).expect("the hub waits");
    let late = answer.recv_timeout(WAIT).expect("an answer");
    assert_eq!(late.expect_err("late"), ReadError::Dropped);
    ended.recv_timeout(WAIT).expect("an end");
    until("the login of A is revoked", || hub.connected() == 1);
    assert_eq!(device.store.state().items[&Item::Login], stored);
    assert_eq!(device.signed_in().account, account(2));
    overview(&b).expect("an overview");
    assert_eq!(opened_login(&device).mark(), b.mark());
}

/// 키 저장소가 없어진 기기에서 메모리의 로그인을 로그아웃한다. Hub에는 새 로그인만 알린다.
#[test]
fn signing_out_reports_items_left_in_a_lost_key_store() {
    let (hub, mut device, _) = setup();
    device.restart();
    device.store.state().open_error = Some(unavailable());
    assert!(matches!(
        open(&device),
        AccountOpened::SignedOut {
            key_store: Some(_),
            ..
        }
    ));
    let login = sign_in(&device, &hub, account(1));
    let left = SignOutEnd::SignedOut {
        items_left: Some((BOTH, unavailable())),
        record: RecordWrite::Written,
        link: HubLink::Ended,
    };
    assert_eq!(sign_out(&device, &login), left);
    assert_eq!((hub.count(REVOKE), hub.connected()), (1, 1));

    // 다시 열 때 지우지 못하면 그대로 남고, 지우면 사라진다.
    let left = |device: &Device| match open(device) {
        AccountOpened::SignedOut { left, .. } => left,
        other => panic!("not signed out: {other:?}"),
    };
    assert_eq!(left(&device), BOTH);
    device.heal();
    assert_eq!(left(&device), LeftItems::default());
}

fn begin_forget(device: &Device) -> Receiver<ForgetEnd> {
    let (sender, ended) = mpsc::channel();
    let done = move |end| sender.send(end).expect("the test waits");
    device.account.forget_records(done).expect("a thread");
    ended
}

fn forget(device: &Device) -> ForgetEnd {
    begin_forget(device).recv_timeout(WAIT).expect("an end")
}

/// 로그인이 저장돼 있는데 기록이 손상된 채 다시 켠 기기.
fn damaged() -> (FakeHub, Device) {
    let (hub, mut device, _) = setup();
    device.restart();
    std::fs::write(device.record(), "{").expect("write");
    let opened = open(&device);
    assert!(
        matches!(opened, AccountOpened::Unusable(RecordsProblem::Damaged)),
        "{opened:?}"
    );
    (hub, device)
}

#[test]
fn forgetting_a_damaged_record_ends_the_stored_login() {
    let link_and_file = |end: ForgetEnd| match end {
        ForgetEnd::Forgotten { link, file_kept } => (link, file_kept.is_some()),
        other => panic!("not forgotten: {other:?}"),
    };
    let (hub, device) = damaged();
    assert_eq!(
        link_and_file(forget(&device)),
        (Some(HubLink::Ended), false)
    );
    assert_eq!((hub.count(REVOKE), hub.connected()), (1, 0));
    // 읽은 로그인은 되살리지 않는다. 새로 로그인할 수 있다.
    assert!(matches!(open(&device), AccountOpened::SignedOut { .. }));
    sign_in(&device, &hub, account(1));

    let (hub, device) = damaged();
    hub.next(REVOKE, Next::Refuse(500, None, String::new()));
    assert_eq!(
        link_and_file(forget(&device)),
        (Some(HubLink::MayRemain), false)
    );
    assert!(!device.record().exists());

    // 파일만 옮기지 못해도 연결은 끊는다. 다시 지울 때는 끊을 것이 없고, 끊었다고 하지 않는다.
    let (hub, device) = damaged();
    fill_backups(&device);
    for link in [Some(HubLink::Ended), None] {
        assert_eq!(link_and_file(forget(&device)), (link, true));
        assert_eq!((hub.count(REVOKE), hub.connected()), (1, 0));
    }

    // 지우지 못하면 알리지 않는다.
    let (hub, device) = damaged();
    device.fail(Op::Delete, Item::Login, denied());
    assert!(matches!(forget(&device), ForgetEnd::ItemsKept(e) if e == denied()));
    assert_eq!((hub.count(REVOKE), hub.connected()), (0, 1));
}

/// 함수가 돌아왔을 때 이미 맡긴 일이라, 바로 이어서 맡긴 일이 그 결과를 본다. 앱을 끄는 쪽은 이것에 기댄다.
#[test]
fn signing_out_and_forgetting_are_queued_before_the_call_returns() {
    for _ in 0..20 {
        let (_hub, device, login) = setup();
        let ended = begin_sign_out(&device, &login);
        let next = device.local.storage(login.mark());
        assert!(next.wait().expect("the worker").is_err(), "it came first");
        assert_eq!(
            ended.recv_timeout(WAIT).expect("an end"),
            signed_out(HubLink::Ended)
        );

        let (_hub, device) = damaged();
        let ended = begin_forget(&device);
        device.local.flush().wait().expect("the worker");
        assert!(!device.record().exists(), "the flush came first");
        ended.recv_timeout(WAIT).expect("an end");
    }
}

/// 키 저장소가 사용자의 답을 기다리는 동안 막히는 것은 그 worker뿐이다. 요청을 보내기, 새 로그인의 시작과 취소, 끝내기는 막히지
/// 않는다.
#[test]
fn a_key_store_that_waits_for_the_user_holds_only_its_worker() {
    let (hub, device, login) = setup();
    let (asked, shown) = mpsc::channel();
    let (answer, answered) = mpsc::channel::<()>();
    device.before(Op::Delete, Item::Login, move || {
        asked.send(()).expect("the test waits");
        // 시험이 먼저 끝나면 오류로 풀린다.
        assert!(answered.recv().is_err());
    });
    let signed_out = begin_sign_out(&device, &login);
    shown.recv_timeout(WAIT).expect("the window is shown");

    // 요청은 나간다. 읽은 것은 이 컴퓨터의 기록과 비교해야 하므로 답은 그 worker를 기다린다.
    let waiting = ask(&login);
    until("a request goes on", || hub.count(OVERVIEW) == 1);

    // 이 시험의 스레드가 앱의 메인 루프다. 여기서 막히면 시험이 끝나지 않는다.
    let (first, ended) = start(&device, options());
    let (second, replaced) = start(&device, options());
    assert!(matches!(
        ended.try_recv(),
        Ok(Err(SignInFailure::Canceled(CancelReason::Replaced)))
    ));
    assert!(second.cancel(CancelReason::User));
    assert!(matches!(
        replaced.try_recv(),
        Ok(Err(SignInFailure::Canceled(CancelReason::User)))
    ));
    assert!(!format!("{first:?} {login:?} {:?}", device.account).is_empty());
    let limit = Duration::from_millis(50);
    let (_, ended) = start(&device, SignInOptions { limit, ..options() });
    let end = ended.recv_timeout(WAIT).expect("an end");
    assert!(matches!(
        end,
        Err(SignInFailure::Canceled(CancelReason::Timeout))
    ));
    assert!(signed_out.try_recv().is_err());

    // 끝낼 때는 부른 쪽이 정한 만큼만 기다린다.
    assert_eq!(
        device.local.flush().wait_for(Duration::from_millis(50)),
        None
    );
    assert_eq!(hub.count(REVOKE), 0);
    drop((device, login, first, second));
    drop(answer);
    // 답을 받으면 맡긴 일을 마친다.
    let end = signed_out.recv_timeout(WAIT).expect("an end");
    assert_eq!(end, self::signed_out(HubLink::Ended));
    let late = waiting.recv_timeout(WAIT).expect("an answer");
    assert_eq!(late.expect_err("late"), ReadError::Dropped);
}

/// 앞 요청의 `done`이 panic해도 그 요청 worker는 다음 요청을 한다. 요청을 끝내지 못해도 `done`은 불린다.
#[test]
fn a_request_after_one_that_panicked_is_still_answered() {
    let (_hub, _device, login) = setup();
    login.read(Vec::new(), |_| panic!("injected"));
    overview(&login).expect("an overview");
}

/// 로그아웃한 것을 기록에 쓰지 못했으면 까닭을 알린다. 남은 항목이 없어도 알린다.
#[test]
fn a_sign_out_that_could_not_be_recorded_says_so() {
    let (hub, device, login) = setup();
    let unblock = device.block_record();
    let end = sign_out(&device, &login);
    let SignOutEnd::SignedOut {
        items_left: None,
        record: RecordWrite::InMemory(reason),
        link: HubLink::Ended,
    } = end
    else {
        panic!("{end:?}");
    };
    assert!(!reason.is_empty());
    assert_eq!(hub.connected(), 0);
    // 다시 열어도 아직 쓰지 못했다고 알리고, 쓴 뒤에는 알리지 않는다.
    let record = |device: &Device| match open(device) {
        AccountOpened::SignedOut { record, .. } => record,
        other => panic!("not signed out: {other:?}"),
    };
    assert_eq!(record(&device), RecordWrite::InMemory(reason));
    unblock();
    device.local.flush().wait().expect("flush");
    assert_eq!(record(&device), RecordWrite::Written);
}

/// 만료된 로그인을 지운 것도 쓰지 못했으면 알 수 있다.
#[test]
fn an_expiry_that_could_not_be_recorded_can_be_seen() {
    let (hub, device, login) = setup();
    assert_eq!(device.local.record().wait(), Ok(RecordWrite::Written));
    hub.end_all();
    let unblock = device.block_record();
    let expired = failure(overview(&login));
    assert_eq!(expired.failure, RequestFailure::LoginRequired);
    let record = device.local.record().wait();
    assert!(matches!(record, Ok(RecordWrite::InMemory(_))), "{record:?}");
    unblock();
}

/// 앞 시도가 성립한 뒤에 시작된 시도까지 승인하면 새 로그인으로 바뀌고, 앞 로그인의 연결은 남지 않는다.
#[test]
fn a_login_replaced_by_a_newer_one_is_disconnected() {
    for id in [account(1), account(2)] {
        let (hub, mut device, former) = setup();
        let newer = sign_in(&device, &hub, id);
        until("the former login is revoked", || hub.connected() == 1);
        assert_eq!(hub.count(REVOKE), 1);
        overview(&newer).expect("the newer login works");
        assert_eq!(sign_out(&device, &former), SignOutEnd::AlreadyOut);
        device.restart();
        assert_eq!(opened_login(&device).mark(), newer.mark());
        overview(&opened_login(&device)).expect("it is kept");
    }
}
