//! 로그아웃한 뒤에 늦게 온 데이터 키, 그리고 키 저장소가 없어진 기기의 로그아웃.

use std::sync::mpsc;

use crate::tests::api::{
    Item, LateKey, LeftItems, LoginMark, Opened, RecordWrite, SignOut, Storage,
};
use crate::tests::data_key::{device_with_key, read_key, state, store_key};
use crate::tests::support::*;
use tasty_account_envelope::DataKey;
use tasty_account_hub::TokenStore as _;

fn sign_out(device: &Device, mark: LoginMark) -> SignOut {
    let out = device.local.sign_out(mark).wait();
    out.expect("worker").expect("signed in")
}

/// 로그아웃보다 먼저 시작한 일의 키가 로그아웃 바로 뒤에 줄을 섰다. 토큰을 지우지 못해 로그인이 그대로여도 받지 않는다.
#[test]
fn a_late_key_does_not_come_back_after_signing_out() {
    for login_stays in [true, false] {
        let (device, mark) = device_with_key();
        device.signed_in();
        if login_stays {
            device.fail(Op::Delete, Item::Login, denied());
        }
        let work = device.local.key_work(mark);
        let (release, wait) = mpsc::channel::<()>();
        device.before(Op::Delete, Item::DataKey, move || {
            wait.recv().expect("released");
        });
        let out = device.local.sign_out(mark);
        let key = DataKey::from_bytes(&[9; 32]);
        let late = device.local.store_data_key(work, state(1), key);
        release.send(()).expect("the worker waits");
        let expected = match login_stays {
            true => SignOut::LoginKept(denied(), RecordWrite::Written),
            false => DONE,
        };
        assert_eq!(out.wait(), Ok(Ok(expected)));
        assert_eq!(late.wait(), Ok(Err(LateKey)));
        assert!(!device.has(Item::DataKey));
        if login_stays {
            assert_eq!(read_key(&device, mark, 1), None);
            // 대조: 로그아웃 뒤에 시작한 일의 키는 받는다.
            assert_eq!(store_key(&device, mark, 1, 8), Storage::System);
            assert_eq!(read_key(&device, mark, 1), Some(8));
        }
    }
}

/// 키를 지우지 못한 로그아웃은 바뀐 것이 없으므로 하던 일의 키를 받는다.
#[test]
fn a_sign_out_that_changed_nothing_does_not_refuse_the_key() {
    let (device, mark) = device_with_key();
    device.signed_in();
    let work = device.local.key_work(mark);
    device.fail(Op::Delete, Item::DataKey, denied());
    assert_eq!(sign_out(&device, mark), SignOut::KeyKept(denied()));
    let key = DataKey::from_bytes(&[9; 32]);
    let stored = device.local.store_data_key(work, state(1), key).wait();
    assert_eq!(stored, Ok(Ok(Storage::System)));
}

const BOTH: LeftItems = LeftItems {
    login: true,
    key: true,
    key_unmarked: false,
};

/// 전에 저장한 로그인과 키가 있는데 키 저장소가 없어진 기기에서, 새 로그인을 로그아웃한 뒤.
fn device_with_items_left() -> Device {
    let (mut device, _) = device_with_key();
    device.store.state().open_error = Some(unavailable());
    let mark = device.sign_in(account(1), "newer");
    let storage = device.local.storage(mark).wait();
    let memory = Storage::MemoryNoKeyStore(unavailable());
    assert_eq!(storage, Ok(Ok(memory)));
    assert_eq!(
        sign_out(&device, mark),
        SignOut::ItemsLeft(BOTH, unavailable(), RecordWrite::Written)
    );
    device.assert_signed_out();
    assert_eq!(device.flags(), (false, true, true));
    assert!(device.discards_key());
    device.restart();
    device
}

#[test]
fn a_login_in_memory_signs_out_although_the_key_store_is_gone() {
    // 저장소가 돌아온 뒤에 열면 남은 항목을 지운다.
    let mut device = device_with_items_left();
    device.assert_signed_out();
    assert!(device.has(Item::Login) && device.has(Item::DataKey));
    device.heal();
    device.assert_signed_out();
    assert!(!device.has(Item::Login) && !device.has(Item::DataKey));
    assert_eq!(device.flags(), (false, false, false));
    assert!(!device.discards_key());
    device.restart();
    device.store.state().opens = 0;
    device.assert_signed_out();
    assert_eq!(device.store.state().opens, 0);

    // 키만 남았을 때도 지운다.
    let device = device_with_items_left();
    device.heal();
    device.store.state().items.remove(&Item::Login);
    device.assert_signed_out();
    assert!(!device.has(Item::DataKey));
}

/// 화면이 알림을 고를 수 있게 로그인과 키를 나누어 알린다.
#[test]
fn what_is_left_is_told_apart() {
    let [login, key] = [(true, false), (false, true)].map(|(login, key)| LeftItems {
        login,
        key,
        key_unmarked: false,
    });
    // 로그아웃할 때 한 항목만 지우지 못했다.
    for (item, left) in [(Item::Login, login), (Item::DataKey, key)] {
        let (mut device, _) = device_with_key();
        device.store.state().open_error = Some(unavailable());
        let mark = device.sign_in(account(1), "newer");
        device.heal();
        device.fail(Op::Delete, item, unavailable());
        let out = SignOut::ItemsLeft(left, unavailable(), RecordWrite::Written);
        assert_eq!(sign_out(&device, mark), out);
        // 다시 켜도, 지워 보고 남은 것을 말한다.
        assert_eq!(device.left_when_opened(), left);
        device.restart();
        assert_eq!(device.left_when_opened(), left);
        device.heal();
        assert_eq!(device.left_when_opened(), LeftItems::default());
    }
    // 둘 다 남았다가 열 때 하나만 지워졌다.
    for (item, left) in [(Item::Login, login), (Item::DataKey, key)] {
        let device = device_with_items_left();
        assert_eq!(device.left_when_opened(), BOTH);
        device.heal();
        device.fail(Op::Delete, item, denied());
        assert_eq!(device.left_when_opened(), left);
    }
    // 만료된 로그인의 키와, 저장소가 없어 읽지 못한 로그인은 남은 항목이 아니다.
    let (device, mark) = device_with_key();
    device.signed_in();
    device.local.login_store(mark).clear();
    assert!(device.has(Item::DataKey));
    assert_eq!(device.left_when_opened(), LeftItems::default());
    let (device, _) = device_with_key();
    device.store.state().open_error = Some(unavailable());
    assert_eq!(device.left_when_opened(), LeftItems::default());
}

/// 지우기 전에 같은 계정으로 다시 로그인해도 남은 키를 쓰지 않는다.
#[test]
fn a_key_left_by_signing_out_is_not_used_again() {
    let mut device = device_with_items_left();
    device.heal();
    device.fail(Op::Delete, Item::DataKey, denied());
    let mark = device.sign_in(account(1), "again");
    assert_eq!(read_key(&device, mark, 1), None);
    assert!(device.has(Item::DataKey));
    device.restart();
    assert_eq!(device.signed_in().mark, mark);
    assert_eq!(read_key(&device, mark, 1), None);
    // 새 키를 저장하면 그것은 다시 켜도 쓴다.
    assert_eq!(store_key(&device, mark, 1, 8), Storage::System);
    assert!(!device.discards_key());
    device.restart();
    device.signed_in();
    assert_eq!(read_key(&device, mark, 1), Some(8));

    // 지울 수 있으면 로그인할 때 지운다.
    let device = device_with_items_left();
    device.heal();
    device.sign_in(account(1), "again");
    assert!(!device.has(Item::DataKey));
}

/// 새 키를 쓰겠다고 적지 못하면 그 키를 저장했다고 하지 않는다. 다음 실행이 버리기 때문이다.
#[test]
fn a_new_key_is_not_stored_while_the_record_still_discards_it() {
    let device = device_with_items_left();
    device.heal();
    device.fail(Op::Delete, Item::DataKey, denied());
    let mark = device.sign_in(account(1), "again");
    device.heal();
    let (undo, blocked) = mpsc::channel();
    let path = device.record();
    device.before(Op::Set, Item::DataKey, move || {
        undo.send(block(path)).expect("the test waits");
    });
    let stored = store_key(&device, mark, 1, 8);
    assert!(matches!(stored, Storage::MemoryNoRecord(_)), "{stored:?}");
    assert_eq!(read_key(&device, mark, 1), Some(8));
    assert!(!device.has(Item::DataKey));
    blocked.recv().expect("blocked")();
}

/// 풀거나 허용하면 지울 수 있는 때와, 토큰이 키 저장소에 있는 로그인은 로그아웃하지 않는다.
#[test]
fn signing_out_stops_when_the_items_can_still_be_deleted() {
    // 메모리에만 있는 로그인이지만 거부됐다.
    let (mut device, _) = device_with_key();
    device.fail(Op::Set, Item::Login, denied());
    device.fail(Op::Delete, Item::DataKey, denied());
    let mark = device.sign_in(account(1), "newer");
    assert_eq!(sign_out(&device, mark), SignOut::KeyKept(denied()));
    assert_eq!(device.signed_in().mark, mark);

    // 키 저장소에 있는 로그인이다.
    let (stored, mark) = device_with_key();
    stored.signed_in();
    stored.store.state().open_error = Some(unavailable());
    assert_eq!(sign_out(&stored, mark), SignOut::KeyKept(unavailable()));
    assert_eq!(stored.signed_in().mark, mark);
    assert!(!stored.discards_key());

    // 키는 저장소가 답하지 않아 남기고, 앞 토큰은 거부됐다. 로그인은 그대로지만 그 키는 쓰지 않는다.
    device.restart();
    device.heal();
    let mark = device.sign_in(account(1), "stored");
    assert_eq!(store_key(&device, mark, 1, 7), Storage::System);
    device.fail(Op::Set, Item::Login, denied());
    device.fail(Op::Delete, Item::Login, denied());
    device.save(mark, account(1), "rotated").expect("in memory");
    device.fail(Op::Delete, Item::DataKey, unavailable());
    assert_eq!(
        sign_out(&device, mark),
        SignOut::LoginKept(denied(), RecordWrite::Written)
    );
    assert!(device.discards_key());
    assert_eq!(read_key(&device, mark, 1), None);
}

/// 키를 지우지도, 버린다고 적지도 못한 로그아웃. 만료된 로그인의 키를 보관하던 기기가 키 저장소와 기록 파일을 모두 쓸 수
/// 없을 때 같은 계정으로 로그인했다가 로그아웃했다. 돌려준 함수가 기록 파일을 다시 쓸 수 있게 한다.
fn device_with_an_unmarked_key() -> (Device, impl FnOnce() + Send) {
    let (mut device, mark) = device_with_key();
    device.signed_in();
    device.local.login_store(mark).clear();
    device.restart();
    assert_eq!(device.flags(), (false, false, true));
    assert!(!device.discards_key());

    device.store.state().open_error = Some(unavailable());
    let mark = device.sign_in(account(1), "newer");
    let unblock = device.block_record();
    let out = sign_out(&device, mark);
    let left = LeftItems {
        login: false,
        key: true,
        key_unmarked: true,
    };
    let SignOut::ItemsLeft(items, error, RecordWrite::InMemory(reason)) = out else {
        panic!("{out:?}");
    };
    assert_eq!((items, error), (left, unavailable()));
    assert!(!reason.is_empty());
    assert_eq!(device.left_when_opened(), left);
    (device, unblock)
}

/// 이번 실행에서는 그 키를 쓰지 않고, 다음 쓰기나 끝날 때 버린다고 적으면 다음 실행도 쓰지 않는다.
#[test]
fn a_key_that_was_not_marked_is_not_used_and_marked_later() {
    // 끝날 때 적었다.
    let (mut device, unblock) = device_with_an_unmarked_key();
    unblock();
    device.restart();
    assert!(device.discards_key());
    device.heal();
    device.fail(Op::Delete, Item::DataKey, denied());
    let mark = device.sign_in(account(1), "again");
    assert_eq!(read_key(&device, mark, 1), None);
    assert!(device.has(Item::DataKey));

    // 같은 실행에서 다시 로그인했다. 아직 적지 못했다.
    let (device, unblock) = device_with_an_unmarked_key();
    device.heal();
    device.fail(Op::Delete, Item::DataKey, denied());
    let mark = device.sign_in(account(1), "again");
    assert_eq!(read_key(&device, mark, 1), None);
    // 다음 쓰기에서 적는다.
    unblock();
    let written = device.local.set_device_name(None).wait();
    assert_eq!(written, Ok(Ok(RecordWrite::Written)));
    assert!(device.discards_key());
}

/// 끝내 적지 못하고 꺼졌다. 파일은 만료된 로그인의 키를 보관하던 때 그대로라 구별할 수 없어, 같은 계정이면 쓰인다. 막을 수
/// 없는 한계다. 다른 계정에서는 쓰이지 않고 지워진다.
#[test]
fn a_key_that_was_never_marked_is_not_used_by_another_account() {
    let (device, unblock) = device_with_an_unmarked_key();
    unblock();
    let disk = device.disk();
    assert!(!device.discards_key());

    let next = Device::from_disk(&disk);
    next.assert_signed_out();
    let mark = next.sign_in(account(2), "other");
    assert_eq!(read_key(&next, mark, 1), None);
    assert!(!next.has(Item::DataKey));

    // 지우지 못해도 쓰이지 않는다.
    let next = Device::from_disk(&disk);
    next.fail(Op::Delete, Item::DataKey, denied());
    let mark = next.sign_in(account(2), "other");
    assert_eq!(read_key(&next, mark, 1), None);
    assert!(next.has(Item::DataKey));

    let next = Device::from_disk(&disk);
    let mark = next.sign_in(account(1), "same");
    assert_eq!(read_key(&next, mark, 1), Some(7));
    // 로그인한 뒤 다시 로그아웃하면 지워진다.
    assert_eq!(sign_out(&next, mark), SignOut::Done(RecordWrite::Written));
    assert!(!next.has(Item::DataKey));
}

/// 앞 로그인의 표식을 파일에서 지우지 못한 채 로그아웃하고 꺼지면 다음 실행은 앞 로그인으로 시작한다. 그때 다시 로그아웃하면
/// 두 항목이 모두 지워진다.
#[test]
fn a_sign_out_that_was_never_written_starts_with_the_earlier_login() {
    let (device, earlier) = device_with_key();
    device.store.state().open_error = Some(unavailable());
    device.open();
    let unblock = device.block_record();
    let mark = device.sign_in(account(1), "newer");
    let out = sign_out(&device, mark);
    let left = LeftItems {
        key_unmarked: true,
        ..BOTH
    };
    let SignOut::ItemsLeft(items, _, RecordWrite::InMemory(_)) = out else {
        panic!("{out:?}");
    };
    assert_eq!(items, left);
    // 다시 열어도 기록을 쓰지 못했다는 것까지 알린다.
    let opened = device.open();
    assert!(
        matches!(
            &opened,
            Opened::SignedOut { left: items, record: RecordWrite::InMemory(_), .. } if *items == left
        ),
        "{opened:?}"
    );
    unblock();
    let next = Device::from_disk(&device.disk());
    assert_eq!(next.signed_in().mark, earlier);
    assert_eq!(read_key(&next, earlier, 1), Some(7));
    assert_eq!(
        sign_out(&next, earlier),
        SignOut::Done(RecordWrite::Written)
    );
    assert!(!next.has(Item::Login) && !next.has(Item::DataKey));
    next.assert_signed_out();

    // 끝나기 전에 키 저장소가 돌아오면 여는 것이 지운다.
    let (device, _) = device_with_key();
    device.store.state().open_error = Some(unavailable());
    device.open();
    let _blocked = device.block_record();
    let mark = device.sign_in(account(1), "newer");
    sign_out(&device, mark);
    device.heal();
    assert_eq!(device.left_when_opened(), LeftItems::default());
    assert!(!device.has(Item::Login) && !device.has(Item::DataKey));
}
