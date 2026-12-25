//! 응답을 잃은 암호 변경을 들고 있다가 새로 읽은 목록으로 정하는 길과, 새 복구 키의 지문.

use crate::tests::api::{
    Block, ChangeEnd, ChangeFate, ForgetAccountEnd, HubLink, Item, KeyTask, Moved, NewKey,
    NewPassword, Password, PendingChange, Reason, RecordWrite, Sharing, SignOutEnd, Snapshot,
    Tried,
};
use crate::tests::hub::{Next, OVERVIEW, Request};
use crate::tests::password::{expire_at, operation, pending, rig_for};
use crate::tests::rig::*;
use crate::tests::snapshot::unlocked;
use crate::tests::stored::{KEYS, PASSWORD, Stored, document};
use crate::tests::support::*;

const NEXT: &str = "the next passphrase";
const THEIRS: &str = "their passphrase";

fn refuse(status: u16) -> Next {
    Next::Refuse(status, None, String::new())
}

fn new(password: &str) -> NewPassword {
    NewPassword::check(password, password).expect("a good password")
}

fn read(rig: &Rig, held: &[PendingChange]) -> Snapshot {
    let read = answer(|done| rig.login.read(held.to_vec(), done));
    wait(&read).expect("a snapshot")
}

fn sent(rig: &Rig) -> Request {
    let state = rig.hub.state();
    let last = state.requests.iter().rev().find(|r| r.line == KEYS);
    last.expect("a change was sent").clone()
}

/// 길에서 늦어진 요청이 이제 닿는다.
fn arrives(rig: &Rig, request: &Request) -> u16 {
    rig.stored(|stored| stored.answer(request)).0
}

/// 요청이 닿지 않은 채 응답을 잃었다.
fn lost(rig: &Rig, task: KeyTask) -> (PendingChange, Request) {
    rig.hub.next(KEYS, Next::Cut);
    rig.hub.next(KEYS, Next::Cut);
    let end = rig.run(operation(rig, &rig.snapshot(), task)).end;
    let ChangeEnd::Unchanged {
        pending: Some(held),
        cleared: false,
    } = end
    else {
        panic!("it may still arrive: {end:?}");
    };
    (held, sent(rig))
}

fn made(held: &PendingChange, now: &Snapshot) -> Option<NewKey> {
    match held.fate_in(now) {
        ChangeFate::Made(key) => key,
        other => panic!("not made: {other:?}"),
    }
}

/// 파일에 있는 지문의 수.
fn notes(rig: &Rig) -> usize {
    let json = rig.device.record_json();
    let hubs = json["hubs"].as_object().expect("the hubs");
    let notes = hubs.values().filter_map(|hub| hub.get("key_notes"));
    notes
        .filter_map(|notes| notes.get(account(1).to_string())?.as_array())
        .map(Vec::len)
        .sum()
}

/// 늦게 닿은 변경은 보통의 읽기로 성공처럼 끝난다. 데이터 키가 이 기기에 있고 칸이 바로 열린다.
#[test]
fn a_change_that_arrived_late_is_finished_by_reading() {
    for task in [
        KeyTask::Enable,
        KeyTask::Change,
        KeyTask::Renew,
        KeyTask::Recover,
    ] {
        let rig = rig_for(task);
        let (held, request) = lost(&rig, task);
        assert_eq!(
            held.fate_in(&read(&rig, std::slice::from_ref(&held))),
            ChangeFate::Open
        );
        assert_eq!(notes(&rig), 1);
        assert_eq!(arrives(&rig, &request), 200);

        let now = read(&rig, std::slice::from_ref(&held));
        let key = made(&held, &now).expect("a new key");
        assert_eq!(now.sharing(), Some(Sharing::Encrypted), "{task:?}");
        assert_eq!(shapes(&now)[0], "first");
        assert!(rig.device.has(Item::DataKey));
        assert!(now.has_key_note() && !key.is_replaced_in(&now));
        assert_eq!(rig.hub.count(KEYS), 2);
        // 키를 버린 뒤에는 들고 있는 것 없이도 열린다.
        assert_eq!(rig.snapshot().sharing(), Some(Sharing::Encrypted));

        let kept = rig.device.local.key_is_kept(&key).wait();
        assert_eq!(kept, Ok(RecordWrite::Written));
        assert_eq!(notes(&rig), 0);
        assert!(!rig.snapshot().has_key_note());

        rig.stored(|stored| {
            stored.unlock(if task == KeyTask::Renew {
                PASSWORD
            } else {
                NEXT
            });
            stored.other_sets_password(THEIRS);
        });
        assert!(key.is_replaced_in(&rig.snapshot()));
    }
}

/// 새 키 상태와 함께 칸 하나만 옛것이어도 키 상태는 받아들인 것이다.
#[test]
fn an_older_slot_does_not_hide_the_new_key() {
    let rig = rig_for(KeyTask::Enable);
    let (held, request) = lost(&rig, KeyTask::Enable);
    arrives(&rig, &request);
    rig.stored(|stored| stored.slots[0].generation -= 1);
    let now = read(&rig, std::slice::from_ref(&held));
    assert!(made(&held, &now).is_some());
    assert_eq!(shapes(&now), ["Older", "Empty", "Empty"]);
    assert!(now.has_key_note());
}

/// 되었거나 더는 될 수 없다고 나올 때까지 들고 있는다.
#[test]
fn a_held_change_is_dropped_only_when_it_can_not_arrive_any_more() {
    let rig = rig_for(KeyTask::Change);
    let (held, request) = lost(&rig, KeyTask::Change);
    // 읽은 것이 보낼 때보다 옛것이다.
    rig.stored(|stored| stored.revision -= 1);
    assert_eq!(held.fate_in(&rig.snapshot()), ChangeFate::Open);
    rig.stored(|stored| stored.revision += 1);
    // 막힌 상태로는 정하지 않는다.
    let before = rig.stored(|stored| std::mem::replace(stored, Stored::new(account(1))));
    assert_eq!(rig.snapshot().block(), Some(Block::KeyStateMissing));
    assert_eq!(held.fate_in(&rig.snapshot()), ChangeFate::Open);
    assert_eq!(notes(&rig), 1);
    rig.stored(|stored| *stored = before);

    rig.stored(|stored| stored.other_saves(1, &document("theirs")));
    assert_eq!(held.fate_in(&rig.snapshot()), ChangeFate::NotMade);
    assert_eq!(notes(&rig), 0);
    assert_eq!(arrives(&rig, &request), 409);

    let rig = rig_for(KeyTask::Change);
    let (held, request) = lost(&rig, KeyTask::Change);
    rig.stored(|stored| stored.other_sets_password(THEIRS));
    assert_eq!(held.fate_in(&rig.snapshot()), ChangeFate::Replaced);
    assert_eq!(notes(&rig), 0);
    assert_eq!(arrives(&rig, &request), 409);
}

/// 평문의 키 상태는 누가 만들어도 같다. 칸까지 같아야 이 변경이다.
#[test]
fn a_plain_change_is_made_only_with_its_own_slots() {
    for task in [KeyTask::Disable, KeyTask::StartOver] {
        let rig = rig_for(task);
        let (held, request) = lost(&rig, task);
        assert_eq!(notes(&rig), 0);
        assert_eq!(arrives(&rig, &request), 200);
        let now = rig.snapshot();
        assert_eq!(held.fate_in(&now), ChangeFate::Made(None));
        assert!(!now.has_key_note());

        let rig = rig_for(task);
        let (held, _) = lost(&rig, task);
        rig.stored(|stored| {
            stored.other_turns_password_off();
            stored.set(1, Some(b"XXXX\x01".to_vec()));
        });
        assert_eq!(held.fate_in(&rig.snapshot()), ChangeFate::Replaced);
    }
}

/// 같은 키 세대에서 보낸 앞의 변경이 됐을 때, 뒤의 것이 같은 일이었는지.
#[test]
fn the_later_change_knows_whether_it_wanted_the_same() {
    let start = || {
        let rig = rig_for(KeyTask::Change);
        let snapshot = rig.snapshot();
        let (first, request) = lost(&rig, KeyTask::Change);
        (rig, snapshot, first, request)
    };
    let current = || Password::new(PASSWORD);
    for (made_operation, same) in [
        (
            (|s: &Snapshot, p| s.to_change(p, new(NEXT))) as fn(&Snapshot, Password) -> _,
            true,
        ),
        (|s, p| s.to_change(p, new(THEIRS)), false),
        // 앞의 변경은 암호를 바꿨는데 새 복구 키만 만들려고 했다.
        (|s, p| s.to_renew(p), false),
        (|s, p| s.to_disable(p), false),
        (|s, _| s.to_start_over(), false),
    ] {
        let (rig, snapshot, first, request) = start();
        let operation = made_operation(&snapshot, current()).expect("encrypted");
        rig.hub.next(
            KEYS,
            Next::Before(Box::new(move |stored| {
                assert_eq!(stored.answer(&request).0, 200);
            })),
        );
        let end = rig.run(operation.after(vec![first.clone()])).end;
        let ChangeEnd::Conflict {
            unsure: false,
            tried,
            ..
        } = end
        else {
            panic!("the first one was made: {end:?}");
        };
        assert!(tried.started_with(&first));
        assert_eq!(tried.wanted_the_same_as(&first), same);
        // 뒤의 키는 버렸고 앞의 지문은 남는다.
        let now = read(&rig, std::slice::from_ref(&first));
        assert!(made(&first, &now).is_some());
        assert_eq!(notes(&rig), 1);
    }
}

/// 앞의 새 키를 확인하기 전에 그 키 상태에서 보낸 변경은 따로 정한다.
#[test]
fn a_change_from_the_new_keys_is_judged_on_its_own() {
    let rig = rig_for(KeyTask::Enable);
    let (first, request) = lost(&rig, KeyTask::Enable);
    arrives(&rig, &request);
    let now = read(&rig, std::slice::from_ref(&first));
    let key = made(&first, &now).expect("a new key");
    rig.hub.next(KEYS, Next::Cut);
    rig.hub.next(KEYS, Next::Cut);
    let change = now.to_change(Password::new(NEXT), new(THEIRS));
    let end = rig.run(change.expect("encrypted")).end;
    let ChangeEnd::Unchanged {
        pending: Some(second),
        ..
    } = end
    else {
        panic!("{end:?}");
    };
    let request = sent(&rig);
    let held = [first.clone(), second.clone()];
    let now = read(&rig, &held);
    assert!(!key.is_replaced_in(&now) && now.has_key_note());
    assert_eq!(second.fate_in(&now), ChangeFate::Open);
    assert!(!second.tried().started_with(&first));
    assert_eq!(notes(&rig), 2);

    arrives(&rig, &request);
    let now = read(&rig, &held);
    assert!(key.is_replaced_in(&now));
    let second = made(&second, &now).expect("the second key");
    assert_ne!(second, key);
    assert_eq!((notes(&rig), now.has_key_note()), (1, true));
    assert_eq!(now.sharing(), Some(Sharing::Encrypted));
}

/// 지문은 변경을 보내기 전에 파일에 있고, 되지 않은 것이 확실해지면 그것만 지운다.
#[test]
fn a_note_is_in_the_file_before_the_change_is_sent() {
    let rig = rig_for(KeyTask::Change);
    let (first, _) = lost(&rig, KeyTask::Change);
    let start = || operation(&rig, &rig.snapshot(), KeyTask::Change).after(vec![first.clone()]);
    let started = start();
    let (held, release) = rig.hub.hold(KEYS);
    rig.stored(|stored| stored.revision += 1);
    let ended = rig.begin_run(started);
    held.recv_timeout(crate::tests::sign_in::WAIT)
        .expect("sent");
    assert_eq!(notes(&rig), 2);
    release.send(()).expect("the hub waits");
    let end = wait(&ended).end;
    assert!(matches!(end, ChangeEnd::Conflict { .. }), "{end:?}");
    rig.device.local.flush().wait().expect("the worker");
    assert_eq!(notes(&rig), 1);
    rig.stored(|stored| stored.revision -= 1);

    for next in [refuse(429), refuse(403)] {
        let started = start();
        rig.hub.next(KEYS, next);
        let end = rig.run(started).end;
        assert!(matches!(end, ChangeEnd::Failed { .. }), "{end:?}");
        rig.device.local.flush().wait().expect("the worker");
        assert_eq!(notes(&rig), 1);
    }
}

/// 지문을 파일에 쓰지 못해도 변경은 한다.
#[test]
fn a_note_that_could_not_be_written_does_not_stop_the_change() {
    let rig = rig_for(KeyTask::Enable);
    let started = operation(&rig, &rig.snapshot(), KeyTask::Enable);
    let unblock = rig.device.block_record();
    let end = rig.run(started).end;
    assert!(matches!(end, ChangeEnd::Committed { .. }), "{end:?}");
    let written = rig.device.local.record().wait();
    assert!(matches!(written, Ok(RecordWrite::InMemory(_))));
    unblock();
    rig.device.local.flush().wait().expect("the worker");
    assert_eq!(notes(&rig), 1);
}

/// 키를 보이지 못한 채 꺼진 뒤의 알림. 닫을 때와 기록을 지울 때 무엇이 남는지.
#[test]
fn a_lost_key_is_known_in_the_next_run() {
    let start = || {
        let mut rig = rig_for(KeyTask::Enable);
        let (held, request) = lost(&rig, KeyTask::Enable);
        arrives(&rig, &request);
        drop(held);
        rig.restart();
        rig
    };
    let rig = start();
    // 데이터 키를 잃었으므로 암호로 연다. 알림은 그 전부터 있다.
    let now = rig.snapshot();
    assert_eq!(now.sharing(), Some(Sharing::Locked));
    assert!(now.has_key_note());
    let closed = rig.device.local.close_key_note(&now).expect("a key state");
    assert_eq!(closed.wait(), Ok(RecordWrite::Written));
    assert_eq!(notes(&rig), 0);
    assert!(!rig.snapshot().has_key_note());

    // 로그아웃은 지문을 남긴다.
    let rig = start();
    rig.snapshot();
    let end = wait(&answer(|done| {
        rig.device
            .account
            .sign_out(&rig.login, done)
            .expect("a thread");
    }));
    assert!(matches!(end, SignOutEnd::SignedOut { .. }), "{end:?}");
    assert_eq!(notes(&rig), 1);

    // 칸 하나가 옛것이어도 알리고, 기록을 지운 뒤에도 알린다.
    let rig = start();
    rig.snapshot();
    rig.stored(|stored| stored.slots[1].generation -= 1);
    let now = rig.snapshot();
    assert!(now.has_key_note());
    let target = now.to_forget().expect("an older slot");
    let end = wait(&answer(|done| {
        rig.login.forget_account(target, Vec::new(), done);
    }));
    let ForgetAccountEnd::Forgotten { read, .. } = end else {
        panic!("not forgotten: {end:?}");
    };
    assert!(read.expect("a snapshot").has_key_note());
    assert_eq!(notes(&rig), 1);
}

/// 기록을 지우면 지금 키 상태와 다른 지문은 함께 없어진다.
#[test]
fn deleting_the_record_drops_the_notes_of_other_keys() {
    let rig = rig_for(KeyTask::Change);
    rig.snapshot();
    lost(&rig, KeyTask::Change);
    assert_eq!(notes(&rig), 1);
    rig.stored(|stored| stored.slots[1].generation -= 1);
    let target = rig.snapshot().to_forget().expect("an older slot");
    wait(&answer(|done| {
        rig.login.forget_account(target, Vec::new(), done);
    }));
    assert_eq!(notes(&rig), 0);
}

/// 거절된 뒤 읽지 못한 까닭은, Hub가 기다리라고 했을 때만 바쁘다고 한다.
#[test]
fn a_refused_change_that_could_not_be_read_again_is_certain() {
    let other = || Next::Before(Box::new(|stored| stored.set(2, None)));
    for (wait_for, reason) in [(None, Reason::Busy), (Some(30), Reason::Busy)] {
        let rig = rig_for(KeyTask::Change);
        let started = operation(&rig, &rig.snapshot(), KeyTask::Change);
        rig.hub.next(KEYS, other());
        for _ in 0..2 {
            rig.hub
                .next(OVERVIEW, Next::Refuse(429, wait_for, String::new()));
        }
        let end = rig.run(started);
        let ChangeEnd::Refused {
            reason: told,
            login_ended: false,
            cleared: false,
            ..
        } = end.end
        else {
            panic!("{end:?}");
        };
        assert_eq!(told, reason);
        assert_eq!(end.read_again, wait_for.is_none());
    }

    let rig = rig_for(KeyTask::Change);
    let started = operation(&rig, &rig.snapshot(), KeyTask::Change);
    rig.hub.next(KEYS, other());
    expire_at(&rig, OVERVIEW);
    let end = rig.run(started);
    let expected = matches!(
        end.end,
        ChangeEnd::Refused {
            login_ended: true,
            ..
        }
    );
    assert!(expected && !end.read_again, "{end:?}");

    // 응답을 잃은 뒤라면 모르는 것이다.
    let rig = rig_for(KeyTask::Change);
    let started = operation(&rig, &rig.snapshot(), KeyTask::Change);
    rig.hub.next(KEYS, Next::Cut);
    rig.hub.next(KEYS, Next::Cut);
    expire_at(&rig, OVERVIEW);
    assert!(pending(rig.run(started).end).login_ended());
}

/// 로그아웃을 맡긴 사이 만료돼도 데이터 키는 지워진다. 만료만으로는 남는다.
#[test]
fn signing_out_after_the_login_expired_deletes_the_data_key() {
    for refused in [false, true] {
        let mut rig = rig_for(KeyTask::Change);
        unlocked(&rig, &rig.snapshot());
        assert!(rig.device.has(Item::DataKey));
        expire_at(&rig, OVERVIEW);
        rig.read().expect_err("the login has ended");
        assert!(rig.device.has(Item::DataKey), "another sign in uses it");
        if refused {
            rig.device.fail(Op::Delete, Item::DataKey, denied());
        }
        let end = wait(&answer(|done| {
            rig.device
                .account
                .sign_out(&rig.login, done)
                .expect("a thread");
        }));
        let SignOutEnd::SignedOut {
            items_left, link, ..
        } = end
        else {
            panic!("{end:?}");
        };
        assert_eq!(link, HubLink::Ended);
        assert_eq!(items_left.is_some(), refused);
        assert_eq!(rig.device.has(Item::DataKey), refused);
        // 남은 키는 다시 로그인해도 쓰지 않는다.
        rig.login = crate::tests::sign_in::sign_in(&rig.device, &rig.hub, account(1));
        assert_eq!(rig.snapshot().sharing(), Some(Sharing::Locked));
    }
}

/// 되지 않은 것이 확실한 시도도 뒤에 읽은 상태와 견준다. 저장 칸만 바뀐 것과 키 상태가 바뀐 것은 다르고, 막힌 상태와 앞의
/// 상태로는 달라졌다고 하지 않는다.
#[test]
fn a_try_is_compared_with_what_is_read_after_it() {
    let rig = Rig::plain();
    let before = rig.snapshot();
    rig.stored(|stored| stored.other_saves(1, &document("second")));
    let shown = rig.snapshot();
    let tried = Tried::on(&shown);
    assert_eq!(tried.moved_in(&before), Some(Moved::Nothing));
    assert_eq!(tried.moved_in(&shown), Some(Moved::Nothing));
    assert_eq!(Tried::default().moved_in(&shown), None);
    rig.stored(|stored| stored.other_saves(1, &document("third")));
    assert_eq!(tried.moved_in(&rig.snapshot()), Some(Moved::Slots));
    rig.stored(|stored| stored.other_sets_password(THEIRS));
    assert_eq!(tried.moved_in(&rig.snapshot()), Some(Moved::Keys));
    rig.stored(|stored| *stored = Stored::new(account(1)));
    let blocked = rig.snapshot();
    assert!(blocked.block().is_some());
    assert_eq!(tried.moved_in(&blocked), None);
}
