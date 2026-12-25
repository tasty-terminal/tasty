//! 기록 파일을 쓰지 못해 메모리에만 둔 로그인과 데이터 키를 나중에 키 저장소로 옮긴다.

use std::sync::mpsc;

use crate::tests::api::{Item, Login, LoginMark, RecordWrite, Storage, StoredAt};
use crate::tests::data_key::{read_key, store_key};
use crate::tests::rig::{Rig, wait};
use crate::tests::sign_in::sign_in;
use crate::tests::support::*;
use tasty_account_envelope::{DeviceRecord, KeyEpoch, Mode};

fn storage(device: &Device, mark: LoginMark) -> Storage {
    let storage = device.local.storage(mark).wait();
    storage.expect("worker").expect("signed in")
}

fn write_record(device: &Device) -> RecordWrite {
    let record = DeviceRecord {
        mode: Mode::Plain,
        key_epoch: KeyEpoch::FIRST,
        generations: [None; 3],
    };
    let written = device.local.set_device_record(account(1), record).wait();
    written.expect("worker").expect("records")
}

/// 바뀌는 것이 없어 파일을 쓰지 않는 일.
fn write_nothing(device: &Device) -> RecordWrite {
    let written = device.local.set_device_name(None).wait();
    written.expect("worker").expect("records")
}

/// 기록을 쓸 수 없는 동안 로그인하고, 데이터 키를 두고, 토큰을 한 번 바꾼 기기. 이제는 쓸 수 있다.
fn device_in_memory() -> (Device, LoginMark) {
    let device = Device::new();
    device.assert_signed_out();
    let unblock = device.block_record();
    let mark = device.sign_in(account(1), "old");
    let key = store_key(&device, mark, 1, 7);
    assert!(matches!(key, Storage::MemoryNoRecord(_)), "{key:?}");
    device.save(mark, account(1), "new").expect("rotate");
    let login = storage(&device, mark);
    assert!(matches!(login, Storage::MemoryNoRecord(_)), "{login:?}");
    assert_eq!(device.calls(), []);
    unblock();
    (device, mark)
}

fn assert_in_memory_only(mut device: Device, mark: LoginMark) {
    assert_eq!(device.signed_in().mark, mark);
    assert!(!device.has(Item::Login));
    device.restart();
    device.assert_signed_out();
}

/// 실제로 쓴 성공과, 내용이 같아 쓰지 않은 성공 뒤에 모두 옮긴다.
#[test]
fn a_login_moves_to_the_key_store_once_the_record_can_be_written() {
    for write in [write_record, write_nothing] {
        let (mut device, mark) = device_in_memory();
        assert_eq!(write(&device), RecordWrite::Written);
        assert_eq!(storage(&device, mark), Storage::System);
        assert_eq!(
            device.calls(),
            [(Op::Set, Item::Login), (Op::Set, Item::DataKey)]
        );
        device.restart();
        let login = device.signed_in();
        assert_eq!(login.mark, mark);
        assert_eq!(login.refresh_token.expose(), "new");
        assert_eq!(read_key(&device, mark, 1), Some(7));
    }
}

/// 성립의 첫 쓰기만 실패하고 뒤의 쓰기는 됐다. 파일이 이미 최신이라 다음 쓰기를 기다리면 옮길 때가 오지 않는다.
#[test]
fn a_login_moves_when_a_later_write_of_the_same_login_works() {
    let mut device = Device::new();
    device.sign_in(account(1), "former");
    device.restart();
    device.fail(Op::Get, Item::Login, unavailable());
    device.open();
    device.heal();
    device.store.state().calls.clear();
    let unblock = device.block_record();
    device.before(Op::Delete, Item::Login, unblock);
    let mark = device.sign_in(account(1), "newer");
    assert_eq!(storage(&device, mark), Storage::System);
    let calls = device.calls();
    assert_eq!(calls.first(), Some(&(Op::Delete, Item::Login)));
    assert_eq!(calls.last(), Some(&(Op::Set, Item::Login)));
    device.restart();
    assert_eq!(device.signed_in().refresh_token.expose(), "newer");
}

#[test]
fn a_login_that_cannot_be_moved_stays_in_memory() {
    // 항목을 쓰지 못한다. 이제 까닭은 키 저장소다.
    let (device, mark) = device_in_memory();
    device.fail(Op::Set, Item::Login, denied());
    assert_eq!(write_record(&device), RecordWrite::Written);
    let memory = Storage::MemoryNoKeyStore(denied());
    assert_eq!(storage(&device, mark), memory);
    device.heal();
    // 키 저장소 때문에 메모리에 둔 것은 옮기지 않는다.
    assert_eq!(write_nothing(&device), RecordWrite::Written);
    assert_eq!(storage(&device, mark), memory);
    assert_in_memory_only(device, mark);

    // 항목은 썼는데 표식을 적지 못한다.
    let (device, mark) = device_in_memory();
    let (undo, blocked) = mpsc::channel();
    let path = device.record();
    device.before(Op::Set, Item::Login, move || {
        undo.send(block(path)).expect("the test waits");
    });
    assert_eq!(write_record(&device), RecordWrite::Written);
    let login = storage(&device, mark);
    assert!(matches!(login, Storage::MemoryNoRecord(_)), "{login:?}");
    assert_eq!(device.signed_in().refresh_token.expose(), "new");
    blocked.recv().expect("blocked")();
    assert_in_memory_only(device, mark);
}

/// 끌 때의 쓰기와 로그아웃은 키 저장소를 부르지 않는다. 허용 창이 끝내기를 막을 수 있다.
#[test]
fn closing_and_signing_out_do_not_move_the_login() {
    for sign_out in [false, true] {
        let (device, mark) = device_in_memory();
        let unblock = device.block_record();
        assert!(matches!(write_record(&device), RecordWrite::InMemory(_)));
        unblock();
        device.store.state().opens = 0;
        if sign_out {
            let out = device.local.sign_out(mark).wait();
            assert_eq!(out, Ok(Ok(DONE)));
        } else {
            device.local.flush().wait().expect("flush");
        }
        let accounts = &device.record_json()["hubs"][HUB]["accounts"];
        assert!(accounts[account(1).to_string()].is_object());
        let state = device.store.state();
        assert_eq!((state.opens, state.calls.len()), (0, 0));
    }
}

/// 계정을 쓰는 쪽은 일을 맡긴 뒤 이것으로 기록과 로그인을 둔 곳을 다시 읽는다.
#[test]
fn what_is_settled_follows_the_work_given_before() {
    let mut rig = Rig::new();
    let settled = |rig: &Rig, login: Option<&Login>| {
        let (sender, answer) = mpsc::channel();
        let done = move |record, storage| drop(sender.send((record, storage)));
        rig.device.account.settled(login, done).expect("a thread");
        wait(&answer)
    };
    let written = RecordWrite::Written;
    let system = |key| {
        Some(StoredAt {
            login: Storage::System,
            key,
        })
    };
    let now = settled(&rig, Some(&rig.login));
    assert_eq!(now, (written.clone(), system(None)));
    // 데이터 키만 두지 못한 것은 로그인을 둔 곳을 바꾸지 않는다.
    rig.device.fail(Op::Set, Item::DataKey, denied());
    store_key(&rig.device, rig.login.mark(), 1, 7);
    let memory = Some(Storage::MemoryNoKeyStore(denied()));
    assert_eq!(settled(&rig, Some(&rig.login)).1, system(memory));
    rig.device.heal();
    store_key(&rig.device, rig.login.mark(), 1, 8);
    let both = system(Some(Storage::System));
    assert_eq!(settled(&rig, Some(&rig.login)).1, both);
    assert_eq!(settled(&rig, None), (written.clone(), None));
    let unblock = rig.device.block_record();
    assert!(matches!(
        write_record(&rig.device),
        RecordWrite::InMemory(_)
    ));
    let (record, _) = settled(&rig, Some(&rig.login));
    assert!(matches!(record, RecordWrite::InMemory(_)), "{record:?}");
    unblock();
    let _written = write_record(&rig.device);
    assert_eq!(settled(&rig, Some(&rig.login)).0, written);
    // 끝난 로그인이 있던 곳은 없다.
    let former = rig.login.clone();
    rig.login = sign_in(&rig.device, &rig.hub, account(1));
    assert_eq!(settled(&rig, Some(&former)).1, None);
}
