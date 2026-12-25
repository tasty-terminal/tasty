//! 로그인의 성립, 읽기, 바꾸기, 지우기.

use std::sync::mpsc;

use crate::tests::api::{
    Item, KeyError, KeyStateHash, LoginMark, NotSignedIn, Opened, RecordWrite, SignOut, Storage,
};
use crate::tests::support::*;
use tasty_account_envelope::{DataKey, KeyEpoch, KeyState};
use tasty_account_hub::{DeviceName, TokenStore as _};

fn plain_state() -> KeyStateHash {
    KeyStateHash::of(&KeyState::Plain {
        key_epoch: KeyEpoch::FIRST,
    })
}

#[test]
fn a_login_survives_a_restart() {
    let mut device = Device::new();
    device.assert_signed_out();
    let mark = device.sign_in(account(1), "token-1");
    assert_eq!(device.flags(), (true, true, false));

    device.restart();
    let login = device.signed_in();
    assert_eq!((login.mark, login.account), (mark, account(1)));
    assert_eq!(login.refresh_token.expose(), "token-1");
    assert_eq!(login.storage, Storage::System);

    device.save(mark, account(1), "token-2").expect("rotate");
    device.restart();
    assert_eq!(device.signed_in().refresh_token.expose(), "token-2");
}

/// Hub를 쓰지 않는 사용자에게 잠금 해제 창이 뜨지 않아야 한다.
#[test]
fn the_key_store_is_not_touched_without_a_login() {
    let device = Device::new();
    device.assert_signed_out();
    device
        .local
        .device_name()
        .wait()
        .expect("worker")
        .expect("name");
    let state = device.store.state();
    assert_eq!((state.opens, state.calls.len()), (0, 0));
    assert!(!device.record().exists());
}

/// 로그아웃한 기기도 다시 켰을 때 키 저장소를 부르지 않는다.
#[test]
fn the_key_store_is_not_touched_after_signing_out() {
    let mut device = Device::new();
    let mark = device.sign_in(account(1), "token");
    assert_eq!(device.local.sign_out(mark).wait(), Ok(Ok(DONE)));
    device.restart();
    device.store.state().opens = 0;
    device.store.state().calls.clear();
    device.assert_signed_out();
    let state = device.store.state();
    assert_eq!((state.opens, state.calls.len()), (0, 0));
}

/// 성립의 어느 단계에서 꺼져도 표식을 적은 뒤에만 로그인되어 있고, 아니면 로그아웃 상태이며 항목이 지워진다.
#[test]
fn a_login_exists_only_after_its_last_step() {
    let device = Device::new();
    device.sign_in(account(1), "token");
    let mut disks = device.store.state().disks.clone();
    let last = Disk {
        items: disks.last().expect("a state").items.clone(),
        record: std::fs::read(device.record()).ok(),
    };
    disks.push(last);
    // 저장소를 열 때, 항목을 쓰기 전, 항목을 쓴 뒤, 표식을 적은 뒤.
    assert_eq!(disks.len(), 4, "{disks:?}");
    assert_eq!(
        disks
            .iter()
            .map(|disk| disk.items.len())
            .collect::<Vec<_>>(),
        [0, 0, 1, 1]
    );
    let last = disks.pop().expect("the end");
    for disk in &disks {
        let mut device = Device::from_disk(disk);
        device.assert_signed_out();
        assert!(!device.has(Item::Login));
        assert_eq!(device.flags(), (false, false, false));
        device.sign_in(account(1), "again");
        device.restart();
        assert_eq!(device.signed_in().refresh_token.expose(), "again");
    }
    assert_eq!(
        Device::from_disk(&last).signed_in().refresh_token.expose(),
        "token"
    );
}

/// 앞 로그인과 그 데이터 키가 저장된 기기.
fn device_with_former_login() -> (Device, LoginMark) {
    let device = Device::new();
    let mark = device.sign_in(account(1), "former");
    let stored = device
        .local
        .store_data_key(
            device.local.key_work(mark),
            plain_state(),
            DataKey::from_bytes(&[7; 32]),
        )
        .wait();
    assert_eq!(stored, Ok(Ok(Storage::System)));
    (device, mark)
}

/// 새 로그인이 키 저장소를 부르는 어느 순간에 꺼져도 앞 로그인이 되살아나지 않는다. 키 저장소는 사용자의 허용을
/// 기다리며 오래 멈출 수 있다.
#[test]
fn a_former_login_is_gone_before_the_key_store_is_called() {
    for (next, expired) in [(1, false), (2, false), (2, true)] {
        let (mut device, former) = device_with_former_login();
        if expired {
            // 만료를 기록에도 키 저장소에도 남기지 못했다. 파일에는 앞 표식이 있다.
            let unblock = device.block_record();
            device.fail(Op::Delete, Item::Login, denied());
            device.local.login_store(former).clear();
            unblock();
        } else {
            device.restart();
            device.fail(Op::Get, Item::Login, unavailable());
            assert!(matches!(
                device.open(),
                Opened::SignedOut {
                    key_store: Some(_),
                    ..
                }
            ));
        }
        device.heal();
        assert!(device.flags().0, "the file still has the former mark");
        {
            let mut state = device.store.state();
            state.disks.clear();
            state.calls.clear();
        }
        device.sign_in(account(next), "newer");
        let calls = device.calls();
        assert_eq!(calls.first(), Some(&(Op::Get, Item::DataKey)));
        assert_eq!(calls.last(), Some(&(Op::Set, Item::Login)));
        let disks = device.store.state().disks.clone();
        // 첫 상태는 저장소를 여는 순간이다. 앞 로그인의 항목이 아직 그대로다.
        assert_eq!(disks[0].items.len(), 2);
        for disk in &disks {
            let device = Device::from_disk(disk);
            device.assert_signed_out();
            assert!(!device.has(Item::Login));
        }
        device.restart();
        assert_eq!(device.signed_in().refresh_token.expose(), "newer");
    }
}

/// 앞 표식을 파일에서 지우지 못해도 로그인은 되고, 앞 항목을 지워 되살아나지 않게 한다. 데이터 키는 다른 계정의 것만
/// 지운다.
#[test]
fn a_former_mark_that_stays_in_the_file_does_not_block_the_login() {
    for (next, key_stays) in [(1, true), (2, false)] {
        let (mut device, _) = device_with_former_login();
        device.restart();
        device.fail(Op::Get, Item::Login, unavailable());
        device.open();
        device.heal();
        device.store.state().calls.clear();
        let unblock = device.block_record();
        let mark = device.sign_in(account(next), "newer");
        let storage = device.local.storage(mark).wait().expect("worker");
        assert!(
            matches!(storage, Ok(Storage::MemoryNoRecord(_))),
            "{storage:?}"
        );
        let mut calls = vec![(Op::Delete, Item::Login), (Op::Get, Item::DataKey)];
        if !key_stays {
            calls.push((Op::Delete, Item::DataKey));
        }
        assert_eq!(device.calls(), calls);
        unblock();
        // 파일을 쓰지 못한 채 꺼졌을 때 남는 것. 파일에는 앞 표식이 있다.
        let next = Device::from_disk(&device.disk());
        assert!(next.flags().0);
        assert_eq!(
            (next.has(Item::Login), next.has(Item::DataKey)),
            (false, key_stays)
        );
        next.assert_signed_out();
    }
}

/// 데이터 키를 저장한 뒤 기록 파일만 로그인 직후의 사본으로 돌아갔다. 로그아웃이 키를 남기고 성공하면 안 된다.
#[test]
fn an_older_copy_of_the_record_does_not_hide_the_data_key() {
    let mut device = Device::new();
    let mark = device.sign_in(account(1), "token");
    let older = std::fs::read(device.record()).expect("the record");
    assert_eq!(device.flags(), (true, true, false));
    let stored = device
        .local
        .store_data_key(
            device.local.key_work(mark),
            plain_state(),
            DataKey::from_bytes(&[7; 32]),
        )
        .wait();
    assert_eq!(stored, Ok(Ok(Storage::System)));
    device.restart();
    std::fs::write(device.record(), older).expect("write");
    assert_eq!(device.signed_in().mark, mark);
    device.fail(Op::Delete, Item::DataKey, denied());
    let kept = SignOut::KeyKept(denied());
    assert_eq!(device.local.sign_out(mark).wait(), Ok(Ok(kept)));
    device.heal();
    assert!(device.has(Item::DataKey));
    assert_eq!(device.local.sign_out(mark).wait(), Ok(Ok(DONE)));
    assert_eq!(
        (device.has(Item::Login), device.has(Item::DataKey)),
        (false, false)
    );
}

/// 바꾼 토큰을 저장하지 못했을 때와 만료됐을 때, 지우기를 기다리는 동안 꺼져도 옛 토큰으로 로그인하지 않는다.
#[test]
fn the_mark_is_gone_before_an_old_token_is_deleted() {
    for expired in [true, false] {
        let mut device = Device::new();
        let mark = device.sign_in(account(1), "old");
        let (sender, at_delete) = mpsc::channel();
        let (store, record) = (device.store.clone(), device.record());
        device.before(Op::Delete, Item::Login, move || {
            sender.send(disk(&store, &record)).expect("the test waits");
        });
        if expired {
            device.local.login_store(mark).clear();
        } else {
            device.fail(Op::Set, Item::Login, denied());
            device
                .save(mark, account(1), "new")
                .expect("kept in memory");
        }
        let at_delete = at_delete.recv().expect("the item is deleted");
        assert!(at_delete.items.contains_key(name(Item::Login)));
        let next = Device::from_disk(&at_delete);
        next.assert_signed_out();
        assert!(!next.has(Item::Login));
        device.restart();
        assert_eq!(device.flags(), (false, false, false));
    }
}

/// 표식이 있는데 항목이 없다고 적힌 기록. 로그아웃이 토큰을 남기고 성공하면 안 된다.
#[test]
fn a_mark_means_that_the_item_may_exist() {
    let contradict = |device: &mut Device| {
        device.restart();
        let mut json = device.record_json();
        json["hubs"][HUB]["login_item"] = false.into();
        std::fs::write(device.record(), json.to_string()).expect("write");
    };
    let mut device = Device::new();
    let mark = device.sign_in(account(1), "token");
    contradict(&mut device);
    assert_eq!(device.signed_in().mark, mark);
    device.fail(Op::Delete, Item::Login, denied());
    let kept = SignOut::LoginKept(denied(), RecordWrite::Written);
    assert_eq!(device.local.sign_out(mark).wait(), Ok(Ok(kept)));
    device.heal();
    assert_eq!(device.local.sign_out(mark).wait(), Ok(Ok(DONE)));
    assert!(!device.has(Item::Login));

    // 읽지 못한 채 메모리에만 새로 로그인해도 앞 항목을 지운다.
    let mut device = Device::new();
    device.sign_in(account(1), "former");
    contradict(&mut device);
    device.fail(Op::Get, Item::Login, unavailable());
    device.fail(Op::Set, Item::Login, denied());
    device.open();
    device.sign_in(account(2), "newer");
    assert!(!device.has(Item::Login));
}

#[test]
fn late_work_of_a_replaced_login_does_not_touch_the_next_one() {
    let device = Device::new();
    let a = device.local.begin_attempt().expect("a mark");
    let store_a = device.local.login_store(a);
    // A의 저장이 worker 앞에서 기다리는 동안 B가 지금 시도가 된다.
    let (release, wait) = mpsc::channel::<()>();
    let blocker = {
        device.sign_in(account(9), "busy");
        device.before(Op::Delete, Item::Login, move || {
            wait.recv().expect("released");
        });
        let mark = device.signed_in().mark;
        device.local.sign_out(mark)
    };
    // sign_in이 지금 시도를 바꿨으므로 A를 다시 시작한다.
    let a2 = device.local.begin_attempt().expect("a mark");
    let store_a2 = device.local.login_store(a2);
    let late = std::thread::spawn(move || store_a2.save(&tokens(account(1), "token-a")));
    let b = device.local.begin_attempt().expect("a mark");
    release.send(()).expect("the worker waits");
    assert_eq!(blocker.wait(), Ok(Ok(DONE)));
    assert!(late.join().expect("the thread").is_err());

    device.store.state().calls.clear();
    device.save(b, account(2), "token-b").expect("sign in");
    assert!(store_a.save(&tokens(account(1), "token-a")).is_err());
    store_a.clear();
    device.local.login_store(a2).clear();
    assert_eq!(
        device.local.sign_out(a).wait(),
        Ok(Err(NotSignedIn)),
        "a former login cannot sign the next one out"
    );
    // B의 저장 하나뿐이다.
    assert_eq!(device.calls(), [(Op::Set, Item::Login)]);
    assert_eq!(device.signed_in().refresh_token.expose(), "token-b");
    assert_eq!(device.signed_in().mark, b);
}

#[test]
fn a_canceled_attempt_cannot_sign_in() {
    let device = Device::new();
    let mark = device.local.begin_attempt().expect("a mark");
    assert!(device.local.cancel_attempt(mark));
    assert!(!device.local.cancel_attempt(mark));
    assert!(device.save(mark, account(1), "token").is_err());
    assert_eq!(device.calls(), []);
    device.assert_signed_out();
}

#[test]
fn canceling_a_replaced_attempt_leaves_the_current_one() {
    let device = Device::new();
    let former = device.local.begin_attempt().expect("a mark");
    let current = device.local.begin_attempt().expect("a mark");
    assert!(!device.local.cancel_attempt(former));
    device
        .save(current, account(1), "token")
        .expect("still the current attempt");
    assert_eq!(device.signed_in().mark, current);
}

/// 항목을 쓰는 동안의 취소. 키 저장소에 쓸 때와 메모리에만 둘 때 모두 듣는다.
#[test]
fn canceling_while_the_item_is_written_removes_it() {
    for error in [None, Some(denied())] {
        let mut device = Device::new();
        let mark = device.local.begin_attempt().expect("a mark");
        let local = device.local.clone();
        device.before(Op::Set, Item::Login, move || {
            assert!(local.cancel_attempt(mark));
        });
        if let Some(error) = error {
            device.fail(Op::Set, Item::Login, error);
        }
        assert!(device.save(mark, account(1), "token").is_err());
        assert!(!device.has(Item::Login));
        assert_eq!(device.flags(), (false, false, false));
        device.assert_signed_out();
        device.restart();
        device.assert_signed_out();
    }
}

#[test]
fn a_finished_login_cannot_be_canceled() {
    let device = Device::new();
    let mark = device.sign_in(account(1), "token");
    assert!(!device.local.cancel_attempt(mark));
    assert_eq!(device.signed_in().mark, mark);
}

/// 저장소가 없는 기기: 로그인은 끌 때까지 되고, 로그아웃이 막히지 않고, 다음에도 로그인된다.
#[test]
fn without_a_key_store_the_login_stays_in_memory() {
    let mut device = Device::new();
    device.store.state().open_error = Some(unavailable());
    for round in 0..2 {
        let mark = device.sign_in(account(1), "token");
        let memory = Storage::MemoryNoKeyStore(unavailable());
        assert_eq!(device.local.storage(mark).wait(), Ok(Ok(memory)));
        device.save(mark, account(1), "rotated").expect("rotate");
        assert_eq!(device.signed_in().refresh_token.expose(), "rotated");
        assert_eq!(device.flags(), (false, false, false));
        if round == 0 {
            assert_eq!(device.local.sign_out(mark).wait(), Ok(Ok(DONE)));
            device.assert_signed_out();
        }
        device.restart();
        device.assert_signed_out();
    }
    assert_eq!(device.calls(), []);
}

/// 항목을 쓰지 못한 로그인. 저장소가 나중에 되더라도 이 로그인은 끝까지 메모리에만 있다.
#[test]
fn a_login_that_could_not_be_stored_stays_in_memory() {
    for error in [denied(), unavailable()] {
        let mut device = Device::new();
        device.fail(Op::Set, Item::Login, error.clone());
        let mark = device.sign_in(account(1), "token");
        let storage = device.local.storage(mark).wait().expect("worker");
        assert_eq!(storage, Ok(Storage::MemoryNoKeyStore(error)));
        assert_eq!(device.flags(), (false, false, false));
        device.heal();
        device.save(mark, account(1), "rotated").expect("rotate");
        assert!(!device.has(Item::Login));
        device.restart();
        device.assert_signed_out();
    }
}

#[test]
fn a_record_that_cannot_be_written_keeps_the_login_in_memory() {
    // 항목을 쓰기 전의 기록.
    let device = Device::new();
    device.assert_signed_out();
    let unblock = device.block_record();
    let mark = device.sign_in(account(1), "token");
    let storage = device.local.storage(mark).wait().expect("worker");
    assert!(
        matches!(storage, Ok(Storage::MemoryNoRecord(_))),
        "{storage:?}"
    );
    assert_eq!(device.calls(), []);
    unblock();

    // 표식을 적는 마지막 기록.
    let mut device = Device::new();
    let path = device.record();
    let (undo, blocked) = mpsc::channel();
    device.before(Op::Set, Item::Login, move || {
        undo.send(block(path)).expect("the test waits");
    });
    let mark = device.sign_in(account(1), "token");
    let storage = device.local.storage(mark).wait().expect("worker");
    assert!(
        matches!(storage, Ok(Storage::MemoryNoRecord(_))),
        "{storage:?}"
    );
    assert_eq!(
        device.calls(),
        [(Op::Set, Item::Login), (Op::Delete, Item::Login)]
    );
    assert_eq!(device.signed_in().refresh_token.expose(), "token");
    blocked.recv().expect("blocked")();
    // 쓰지 못한 기록은 끝날 때 다시 쓴다.
    assert_eq!(device.flags(), (false, true, false));
    device.restart();
    assert_eq!(device.flags(), (false, false, false));
    device.assert_signed_out();
}

/// 바꾼 토큰을 저장하지 못하면 다음 실행이 옛 토큰을 보내지 않는다.
#[test]
fn a_rotation_that_cannot_be_stored_drops_the_old_token() {
    for delete_works in [true, false] {
        let mut device = Device::new();
        let mark = device.sign_in(account(1), "old");
        device.fail(Op::Set, Item::Login, denied());
        if !delete_works {
            device.fail(Op::Delete, Item::Login, denied());
        }
        device
            .save(mark, account(1), "new")
            .expect("kept in memory");
        let login = device.signed_in();
        assert_eq!(login.refresh_token.expose(), "new");
        assert_eq!(login.storage, Storage::MemoryNoKeyStore(denied()));
        assert_eq!(device.flags(), (false, !delete_works, false));
        assert_eq!(device.has(Item::Login), !delete_works);

        device.restart();
        // 남은 항목을 지우지 못해도 로그인은 막히지 않는다.
        device.assert_signed_out();
        device.heal();
        device.assert_signed_out();
        assert!(!device.has(Item::Login));
        device.sign_in(account(1), "next");
        device.restart();
        assert_eq!(device.signed_in().refresh_token.expose(), "next");
    }
}

/// 회전은 기록 파일이 필요 없다. 다른 기록을 쓰지 못하는 동안에도 토큰은 키 저장소에 남는다.
#[test]
fn a_rotation_does_not_depend_on_the_record_file() {
    let mut device = Device::new();
    let mark = device.sign_in(account(1), "old");
    let unblock = device.block_record();
    let name = DeviceName::new("desk").expect("a name");
    let written = device.local.set_device_name(Some(name)).wait();
    assert!(
        matches!(written, Ok(Ok(RecordWrite::InMemory(_)))),
        "{written:?}"
    );
    device.save(mark, account(1), "new").expect("rotate");
    assert_eq!(device.signed_in().storage, Storage::System);
    unblock();
    device.restart();
    assert_eq!(device.signed_in().refresh_token.expose(), "new");
}

#[test]
fn reading_the_login_follows_the_kind_of_failure() {
    let signed_in = || {
        let mut device = Device::new();
        device.sign_in(account(1), "token");
        device.restart();
        device.store.state().calls.clear();
        device
    };

    // 잠김: 아무것도 바꾸지 않고, 다시 부르면 읽는다.
    let device = signed_in();
    device.fail(Op::Get, Item::Login, denied());
    let record = std::fs::read(device.record()).expect("the record");
    assert!(matches!(device.open(), Opened::Locked(error) if error == denied()));
    assert_eq!(device.calls(), [(Op::Get, Item::Login)]);
    assert_eq!(std::fs::read(device.record()).expect("the record"), record);
    device.heal();
    assert_eq!(device.signed_in().refresh_token.expose(), "token");

    // 저장소가 없음: 로그아웃 상태이고 새 로그인이 된다. 읽을 수 있게 되면 앞 로그인을 쓴다.
    let mut device = signed_in();
    for on_open in [true, false] {
        if on_open {
            device.store.state().open_error = Some(unavailable());
        } else {
            device.fail(Op::Get, Item::Login, unavailable());
        }
        let opened = device.open();
        assert!(
            matches!(&opened, Opened::SignedOut { key_store: Some(error), .. } if *error == unavailable()),
            "{opened:?}"
        );
        assert_eq!(device.flags(), (true, true, false));
        device.heal();
    }
    device.store.state().open_error = Some(unavailable());
    device.sign_in(account(2), "newer");
    device.heal();
    device.restart();
    // 앞 로그인은 새 로그인이 밀어냈으므로 되살아나지 않는다.
    device.assert_signed_out();
    assert!(!device.has(Item::Login));

    // 없음, 깨짐, 다른 표식, 저장소가 깨졌다고 함.
    let other = Device::new();
    other.sign_in(account(1), "other");
    let other = other.store.state().items[&Item::Login].clone();
    for bytes in [None, Some(b"\x01broken".to_vec()), Some(other)] {
        let device = signed_in();
        match bytes {
            Some(bytes) => device.store.state().items.insert(Item::Login, bytes),
            None => device.store.state().items.remove(&Item::Login),
        };
        device.assert_signed_out();
        assert!(!device.has(Item::Login));
        // 데이터 키는 읽어 보지 않았으므로 있을 수 있다고 남긴다.
        assert_eq!(device.flags(), (false, false, true));
    }
    let device = signed_in();
    device.fail(Op::Get, Item::Login, KeyError::Damaged);
    device.assert_signed_out();
    assert!(!device.has(Item::Login));
}

/// 만료된 로그인. 지우지 못한 항목은 다음에 열 때 지운다.
#[test]
fn an_expired_login_is_deleted_and_the_data_key_stays() {
    let mut device = Device::new();
    let mark = device.sign_in(account(1), "token");
    let (key, state) = (DataKey::from_bytes(&[7; 32]), plain_state());
    let stored = device
        .local
        .store_data_key(device.local.key_work(mark), state, key)
        .wait();
    assert_eq!(stored, Ok(Ok(Storage::System)));
    device.fail(Op::Delete, Item::Login, denied());
    device.local.login_store(mark).clear();
    device.assert_signed_out();
    assert_eq!(device.flags(), (false, true, true));
    device.heal();
    device.restart();
    device.assert_signed_out();
    assert_eq!(device.flags(), (false, false, true));
    assert_eq!(
        (device.has(Item::Login), device.has(Item::DataKey)),
        (false, true)
    );
}

#[test]
fn signing_out_deletes_the_key_first_and_stops_at_a_failure() {
    let setup = || {
        let device = Device::new();
        let mark = device.sign_in(account(1), "token");
        let (key, state) = (DataKey::from_bytes(&[7; 32]), plain_state());
        let stored = device
            .local
            .store_data_key(device.local.key_work(mark), state, key)
            .wait();
        assert_eq!(stored, Ok(Ok(Storage::System)));
        device.store.state().calls.clear();
        (device, mark)
    };
    let (key, login) = ((Op::Delete, Item::DataKey), (Op::Delete, Item::Login));

    let (mut device, mark) = setup();
    assert_eq!(device.local.sign_out(mark).wait(), Ok(Ok(DONE)));
    assert_eq!(device.calls(), [key, login]);
    assert_eq!(device.flags(), (false, false, false));
    device.assert_signed_out();
    assert_eq!(device.local.sign_out(mark).wait(), Ok(Err(NotSignedIn)));
    device.restart();
    device.assert_signed_out();

    let (mut device, mark) = setup();
    device.fail(Op::Delete, Item::DataKey, denied());
    let kept = SignOut::KeyKept(denied());
    assert_eq!(device.local.sign_out(mark).wait(), Ok(Ok(kept)));
    assert_eq!(device.calls(), [key]);
    device.restart();
    assert_eq!(device.signed_in().mark, mark);

    let (mut device, mark) = setup();
    device.fail(Op::Delete, Item::Login, denied());
    let kept = SignOut::LoginKept(denied(), RecordWrite::Written);
    assert_eq!(device.local.sign_out(mark).wait(), Ok(Ok(kept)));
    assert_eq!(device.calls(), [key, login]);
    assert_eq!(device.flags(), (true, true, false));
    device.restart();
    assert_eq!(device.signed_in().mark, mark);
    device.heal();
    assert_eq!(device.local.sign_out(mark).wait(), Ok(Ok(DONE)));

    // 다른 프로그램이 항목을 먼저 지웠어도 지운 것이다.
    let (device, mark) = setup();
    device.store.state().items.clear();
    assert_eq!(device.local.sign_out(mark).wait(), Ok(Ok(DONE)));
}
