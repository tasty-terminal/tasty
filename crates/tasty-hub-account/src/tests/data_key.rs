//! 데이터 키의 보관.

use crate::tests::api::{
    DataKeyRead, Item, KeyError, KeyStateHash, LoginMark, NotSignedIn, Opened, Storage,
};
use crate::tests::support::*;
use tasty_account_envelope::{DataKey, KeyEpoch, KeyState};
use tasty_account_hub::TokenStore as _;

pub fn state(epoch: u64) -> KeyStateHash {
    let key_epoch = KeyEpoch::new(epoch).expect("an epoch");
    KeyStateHash::of(&KeyState::Plain { key_epoch })
}

pub fn store_key(device: &Device, mark: LoginMark, epoch: u64, byte: u8) -> Storage {
    let key = DataKey::from_bytes(&[byte; 32]);
    let stored = device
        .local
        .store_data_key(device.local.key_work(mark), state(epoch), key)
        .wait();
    stored.expect("worker").expect("signed in")
}

/// 키의 첫 바이트. 쓸 키가 없으면 `None`이다.
pub fn read_key(device: &Device, mark: LoginMark, epoch: u64) -> Option<u8> {
    let read = device.local.data_key(mark, state(epoch)).wait();
    match read.expect("worker").expect("signed in") {
        DataKeyRead::Key(key) => Some(key.as_bytes()[0]),
        DataKeyRead::None => None,
        DataKeyRead::Locked(error) => panic!("locked: {error}"),
    }
}

/// 로그인과 데이터 키가 저장된 채 다시 켠 기기.
pub fn device_with_key() -> (Device, LoginMark) {
    let mut device = Device::new();
    let mark = device.sign_in(account(1), "token");
    assert_eq!(store_key(&device, mark, 1, 7), Storage::System);
    device.restart();
    (device, mark)
}

#[test]
fn a_key_is_used_only_for_its_account_and_key_state() {
    let (mut device, mark) = device_with_key();
    device.signed_in();
    assert_eq!(read_key(&device, mark, 1), Some(7));
    assert_eq!(read_key(&device, mark, 2), None);
    // 다른 키 상태를 물었다고 지우지 않는다.
    assert_eq!(read_key(&device, mark, 1), Some(7));
    assert_eq!(store_key(&device, mark, 2, 8), Storage::System);
    assert_eq!(read_key(&device, mark, 1), None);
    assert_eq!(read_key(&device, mark, 2), Some(8));

    // 만료된 뒤 같은 계정으로 다시 로그인하면 그대로 쓴다.
    device.local.login_store(mark).clear();
    device.restart();
    let again = device.sign_in(account(1), "again");
    assert_eq!(read_key(&device, again, 2), Some(8));
    assert_eq!(
        device
            .local
            .data_key(mark, state(2))
            .wait()
            .expect("worker")
            .err(),
        Some(NotSignedIn)
    );

    // 다른 계정으로 바꾸면 앞 계정의 키를 지운다.
    let other = device.sign_in(account(2), "other");
    assert!(!device.has(Item::DataKey));
    assert_eq!(device.flags(), (true, true, false));
    assert_eq!(read_key(&device, other, 2), None);
}

/// 앞 계정의 키를 지우지 못해도 로그인은 되고, 그 키는 쓰이지 않으며, 다음에 읽을 때 지운다.
#[test]
fn a_key_of_another_account_that_stays_is_not_used() {
    let (device, _) = device_with_key();
    device.fail(Op::Delete, Item::DataKey, denied());
    let mark = device.sign_in(account(2), "token");
    assert_eq!(read_key(&device, mark, 1), None);
    assert_eq!(device.flags(), (true, true, true));
    device.heal();
    assert_eq!(read_key(&device, mark, 1), None);
    assert!(!device.has(Item::DataKey));
    assert_eq!(device.flags(), (true, true, false));
}

#[test]
fn reading_the_key_follows_the_kind_of_failure() {
    // 잠김은 로그인 항목과 같은 결과다. 로그인을 반만 읽은 채 두지 않는다.
    let (device, mark) = device_with_key();
    device.fail(Op::Get, Item::DataKey, denied());
    assert!(matches!(device.open(), Opened::Locked(error) if error == denied()));
    assert!(device.has(Item::DataKey));
    device.heal();
    assert_eq!(device.signed_in().mark, mark);
    assert_eq!(read_key(&device, mark, 1), Some(7));

    // 없어도 로그인은 그대로다. 저장소의 실패는 아무것도 지우지 않는다.
    let (device, mark) = device_with_key();
    device.fail(Op::Get, Item::DataKey, unavailable());
    device.signed_in();
    assert_eq!(read_key(&device, mark, 1), None);
    device.heal();
    assert_eq!(read_key(&device, mark, 1), Some(7));

    for bytes in [None, Some(vec![1, 2, 3])] {
        let (device, mark) = device_with_key();
        match bytes {
            Some(bytes) => device.store.state().items.insert(Item::DataKey, bytes),
            None => device.store.state().items.remove(&Item::DataKey),
        };
        device.signed_in();
        assert_eq!(read_key(&device, mark, 1), None);
        assert!(!device.has(Item::DataKey));
        assert_eq!(device.flags(), (true, true, false));
    }

    // 다시 로그인한 뒤에 읽다가 거부된 때.
    let (device, mark) = device_with_key();
    device.fail(Op::Get, Item::DataKey, unavailable());
    device.signed_in();
    device.heal();
    device.fail(Op::Get, Item::DataKey, denied());
    let read = device.local.data_key(mark, state(1)).wait();
    let read = read.expect("worker").expect("signed in");
    assert!(matches!(read, DataKeyRead::Locked(error) if error == denied()));
}

#[test]
fn a_key_that_cannot_be_stored_stays_in_memory_and_the_old_one_goes() {
    let (mut device, mark) = device_with_key();
    device.signed_in();
    device.fail(Op::Set, Item::DataKey, denied());
    let memory = Storage::MemoryNoKeyStore(denied());
    assert_eq!(store_key(&device, mark, 2, 8), memory);
    assert_eq!(read_key(&device, mark, 2), Some(8));
    assert!(!device.has(Item::DataKey));
    assert_eq!(device.flags(), (true, true, false));
    // 로그인은 그대로 키 저장소에 있다.
    device.restart();
    assert_eq!(device.signed_in().mark, mark);
    assert_eq!(read_key(&device, mark, 2), None);

    let unblock = device.block_record();
    device.store.state().calls.clear();
    let stored = store_key(&device, mark, 2, 9);
    assert!(matches!(stored, Storage::MemoryNoRecord(_)), "{stored:?}");
    assert_eq!(device.calls(), [], "nothing is written before the record");
    unblock();
}

#[test]
fn deleting_the_key_keeps_the_login() {
    let (device, mark) = device_with_key();
    device.signed_in();
    device.fail(Op::Delete, Item::DataKey, denied());
    let deleted = device.local.delete_data_key(mark).wait();
    assert_eq!(deleted, Ok(Ok(Err(denied()))));
    assert_eq!(device.flags(), (true, true, true));
    device.heal();
    let deleted = device.local.delete_data_key(mark).wait();
    assert_eq!(deleted, Ok(Ok(Ok::<(), KeyError>(()))));
    assert_eq!(read_key(&device, mark, 1), None);
    assert_eq!(device.flags(), (true, true, false));
    assert_eq!(device.signed_in().mark, mark);
}
