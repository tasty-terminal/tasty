//! 공유 암호의 작업 여섯. 정상 서버가 만들 수 있는 길을 가짜 Hub로 지난다.

use std::sync::mpsc;
use std::time::Duration;

use serde_json::json;

use crate::tests::api::{
    ChangeEnd, Cleaned, Cleanup, Finished, Item, Kept, KeyOperation, KeyTask, Login, NewKey,
    NewPassword, OwnClears, Password, PendingChange, Reason, RecordWrite, RecoveryKey, SaveEnd,
    SignOutEnd, Snapshot, Storage, UnknownClear,
};
use crate::tests::hub::{Next, OVERVIEW, TOKEN};
use crate::tests::rig::*;
use crate::tests::sign_in::{WAIT, sign_in};
use crate::tests::snapshot::unlocked;
use crate::tests::stored::{CLEAR, KEYS, PASSWORD, READ, SAVE, Stored, document};
use crate::tests::support::*;
use tasty_account_envelope::{AccountId, KeyState, Mode};
use tasty_account_hub::SlotId;

const NEXT: &str = "the next passphrase";
const TASKS: [KeyTask; 6] = [
    KeyTask::Enable,
    KeyTask::Change,
    KeyTask::Renew,
    KeyTask::Disable,
    KeyTask::Recover,
    KeyTask::StartOver,
];

fn new_password() -> NewPassword {
    NewPassword::check(NEXT, NEXT).expect("a good password")
}

/// `task`를 할 수 있는 계정. 칸 1에 문서가 있고, 암호화된 계정은 이 기기에 키가 없다.
pub fn rig_for(task: KeyTask) -> Rig {
    let rig = Rig::plain();
    if task != KeyTask::Enable {
        rig.stored(|stored| stored.other_sets_password(PASSWORD));
    }
    rig
}

pub fn operation(rig: &Rig, snapshot: &Snapshot, task: KeyTask) -> KeyOperation {
    let current = Password::new(PASSWORD);
    let made = match task {
        KeyTask::Enable => snapshot.to_enable(new_password()),
        KeyTask::Change => snapshot.to_change(current, new_password()),
        KeyTask::Renew => snapshot.to_renew(current),
        KeyTask::Disable => snapshot.to_disable(current),
        KeyTask::Recover => {
            let key = rig.stored(|stored| stored.recovery_key.clone());
            snapshot.to_recover(key.expect("a recovery key"), new_password())
        }
        KeyTask::StartOver => snapshot.to_start_over(),
    };
    made.expect("it can be done")
}

fn run(rig: &Rig, task: KeyTask) -> Finished<ChangeEnd> {
    rig.run(operation(rig, &rig.snapshot(), task))
}

fn committed(end: ChangeEnd) -> (Option<RecoveryKey>, Kept, bool) {
    match end {
        ChangeEnd::Committed {
            new_key,
            kept,
            blocked,
        } => {
            let recovery_key = new_key.and_then(|key| key.recovery_key().cloned());
            let kept = kept.wait().expect("the worker").expect("signed in");
            (recovery_key, kept, blocked)
        }
        other => panic!("not committed: {other:?}"),
    }
}

fn damaged(end: ChangeEnd) -> Cleanup {
    match end {
        ChangeEnd::DamagedSlots(cleanup) => cleanup,
        other => panic!("nothing to clear: {other:?}"),
    }
}

pub fn pending(end: ChangeEnd) -> PendingChange {
    match end {
        ChangeEnd::Unconfirmed(pending) => pending,
        other => panic!("known: {other:?}"),
    }
}

fn clean(rig: &Rig, cleanup: Cleanup) -> Finished<ChangeEnd> {
    cleaned(rig, cleanup).finished
}

fn cleaned(rig: &Rig, cleanup: Cleanup) -> Cleaned {
    wait(&answer(|done| rig.login.clean(cleanup, done)))
}

fn confirm(login: &Login, pending: &PendingChange) -> Finished<ChangeEnd> {
    wait(&answer(|done| login.confirm(pending, done)))
}

/// 보낸 암호 변경과 비우기의 수.
fn writes(rig: &Rig) -> (usize, usize) {
    let count = |method| rig.hub.settings_requests(method);
    (count("PUT"), count("DELETE"))
}

fn damage(rig: &Rig, slot: usize) {
    rig.stored(|stored| stored.set(slot, Some(b"XXXX\x01broken".to_vec())));
}

pub fn expire_at(rig: &Rig, line: &'static str) {
    rig.hub.next(line, Next::Refuse(401, None, String::new()));
    let invalid = r#"{"error":"invalid_grant"}"#.to_owned();
    rig.hub.next(TOKEN, Next::Refuse(400, None, invalid));
}

/// 작업이 끝난 계정을 여는 암호. 평문이면 없다.
fn password_after(task: KeyTask) -> Option<&'static str> {
    match task {
        KeyTask::Enable | KeyTask::Change | KeyTask::Recover => Some(NEXT),
        KeyTask::Renew => Some(PASSWORD),
        KeyTask::Disable | KeyTask::StartOver => None,
    }
}

/// 서버의 상태가 `task`를 마친 것이다. 칸 1의 문서는 모두 비우기에서만 없어진다.
fn assert_done(rig: &Rig, task: KeyTask, recovery_key: Option<&RecoveryKey>) {
    let kept = (task != KeyTask::StartOver).then(|| document("first"));
    rig.stored(|stored| {
        if let Some(password) = password_after(task) {
            stored.unlock(password);
            let state = stored.key_state.as_ref().expect("a key state").to_string();
            let state = KeyState::from_json(&state).expect("a key state");
            let account = AccountId::from_bytes(stored.id.into_bytes());
            let key = recovery_key.expect("a new recovery key");
            let opened = state.unlock_with_recovery_key(&account, key);
            assert!(opened.is_ok(), "{task:?}");
        } else {
            assert!(recovery_key.is_none(), "{task:?}");
        }
        assert_eq!(stored.is_encrypted(), recovery_key.is_some(), "{task:?}");
        assert_eq!(stored.open(0, None), kept, "{task:?}");
        assert_eq!(stored.open(1, None), None, "{task:?}");
    });
}

/// 여섯 작업이 확정되면 새 키와 기록이 이 기기에 있고 이어서 읽으면 바로 열린다.
#[test]
fn each_task_ends_with_its_keys_on_this_device() {
    for task in TASKS {
        let rig = rig_for(task);
        let end = run(&rig, task);
        assert!(end.read_again);
        let (recovery_key, kept, blocked) = committed(end.end);
        assert_done(&rig, task, recovery_key.as_ref());
        let encrypted = password_after(task).is_some();
        let expected = Kept {
            storage: encrypted.then_some(Storage::System),
            record: RecordWrite::Written,
        };
        assert_eq!((kept, blocked), (expected, false), "{task:?}");
        assert_eq!(rig.device.has(Item::DataKey), encrypted, "{task:?}");
        assert_eq!((rig.hub.count(KEYS), writes(&rig)), (1, (1, 0)));

        let record = rig.record().expect("a record");
        let mode = if encrypted {
            Mode::Encrypted
        } else {
            Mode::Plain
        };
        let now = rig.stored(|stored| (stored.epoch(), stored.slots[0].generation));
        assert_eq!((record.mode, record.key_epoch.get()), (mode, now.0));
        assert_eq!(rig.generations(), [Some(now.1); 3]);
        let first = if task == KeyTask::StartOver {
            "Empty"
        } else {
            "first"
        };
        assert_eq!(shapes(&rig.snapshot()), [first, "Empty", "Empty"]);
    }
}

/// 한 번도 저장하지 않은 계정에서 켜고 첫 문서를 저장한다. 문서는 평문으로 나가지 않는다.
#[test]
fn the_first_document_after_turning_the_password_on_is_encrypted() {
    let rig = Rig::new();
    let (key, _, _) = committed(run(&rig, KeyTask::Enable).end);
    assert!(key.is_some());
    let end = rig.save(&rig.snapshot(), TWO, "secret name").end;
    assert!(matches!(end, SaveEnd::Saved { .. }));

    let state = rig.hub.state();
    let sent = state.requests.iter().filter(|r| r.line.starts_with("PUT"));
    let sent = sent.collect::<Vec<_>>();
    assert_eq!([&*sent[0].line, &*sent[1].line], [KEYS, SAVE[1]]);
    assert_eq!(sent.len(), 2);
    let body = |at: usize| serde_json::from_str::<serde_json::Value>(&sent[at].body).expect("json");
    for slot in body(0)["slots"].as_array().expect("three slots") {
        assert!(slot["payload"].is_null());
    }
    // `TSE1`의 Base64.
    let payload = body(1)["payload"].as_str().expect("a payload").to_owned();
    assert!(payload.starts_with("VFNFM"), "{}", &payload[..8]);
}

/// 어느 상태에서 무엇을 할 수 있는지.
#[test]
fn a_task_is_made_only_in_a_state_that_allows_it() {
    let allowed = |snapshot: &Snapshot| TASKS.map(|task| snapshot.allows(task));
    let only_enable = [true, false, false, false, false, false];
    let but_enable = only_enable.map(|allowed| !allowed);
    assert_eq!(allowed(&Rig::new().snapshot()), only_enable);
    let rig = Rig::plain();
    assert_eq!(allowed(&rig.snapshot()), only_enable);
    rig.stored(|stored| stored.other_sets_password(PASSWORD));
    let locked = rig.snapshot();
    assert_eq!(allowed(&locked), but_enable);
    assert_eq!(allowed(&unlocked(&rig, &locked)), but_enable);
    assert!(locked.to_enable(new_password()).is_none());

    // 칸 하나만 옛것이어도 세 칸을 바꾸는 작업은 없다.
    rig.stored(|stored| stored.slots[1].generation = 1);
    assert_eq!(allowed(&rig.snapshot()), [false; 6]);

    let only_empty = [false, false, false, false, false, true];
    for (state, expected) in [
        (
            json!({ "v": 1, "mode": "other", "key_epoch": 2 }),
            only_empty,
        ),
        (
            json!({ "v": 2, "mode": "plain", "key_epoch": 2 }),
            [false; 6],
        ),
    ] {
        let rig = rig_for(KeyTask::Change);
        rig.snapshot();
        rig.stored(|stored| stored.key_state = Some(state));
        assert_eq!(allowed(&rig.snapshot()), expected);
    }
    let rig = Rig::plain();
    rig.snapshot();
    rig.stored(|stored| *stored = Stored::new(account(1)));
    assert_eq!(allowed(&rig.snapshot()), [false; 6]);
}

/// 틀린 암호와 복구 키는 손상된 칸이 있어도 아무것도 보내지 않는다. 데이터 키가 이 기기에 있어도 그렇다.
#[test]
fn a_wrong_password_sends_nothing() {
    let rig = rig_for(KeyTask::Change);
    damage(&rig, 1);
    let snapshot = unlocked(&rig, &rig.snapshot());
    let wrong = || Password::new("not the passphrase");
    let other = Rig::plain();
    other.stored(|stored| stored.other_sets_password(PASSWORD));
    let key = other.stored(|stored| stored.recovery_key.clone());
    for operation in [
        snapshot.to_change(wrong(), new_password()),
        snapshot.to_renew(wrong()),
        snapshot.to_disable(wrong()),
        snapshot.to_recover(key.expect("a recovery key"), new_password()),
    ] {
        let end = rig.run(operation.expect("encrypted"));
        assert!(matches!(end.end, ChangeEnd::Wrong), "{end:?}");
        assert!(!end.read_again);
    }
    assert_eq!(writes(&rig), (0, 0));
    // 맞는 암호는 손상된 칸을 묻는다.
    damaged(rig.run(operation(&rig, &snapshot, KeyTask::Change)).end);
    assert_eq!(writes(&rig), (0, 0));
}

/// 열리지 않는 칸은 확인을 받고 비운 뒤 이어 간다. 모두 비우기만 묻지 않고 한 요청으로 한다.
#[test]
fn damaged_slots_are_cleared_only_after_they_were_named() {
    for task in TASKS {
        let rig = rig_for(task);
        damage(&rig, 1);
        damage(&rig, 2);
        let end = run(&rig, task);
        if task == KeyTask::StartOver {
            committed(end.end);
            assert_eq!(writes(&rig), (1, 0));
            continue;
        }
        assert!(!end.read_again);
        let cleanup = damaged(end.end);
        assert_eq!(
            (cleanup.slots(), cleanup.cleared()),
            (&[TWO, THREE][..], false)
        );
        assert!(
            cleanup.snapshot().slots().expect("open")[1]
                .saved_at
                .is_some()
        );
        assert_eq!(writes(&rig), (0, 0), "{task:?}");

        let (key, _, blocked) = committed(clean(&rig, cleanup).end);
        assert_done(&rig, task, key.as_ref());
        assert!(!blocked);
        assert_eq!(writes(&rig), (1, 2), "{task:?}");
    }
}

/// 멈추게 한 칸과, 손상된 칸을 비운 뒤인지.
#[track_caller]
fn assert_newer(end: &ChangeEnd, stopping: &[SlotId], after_clearing: bool) {
    match end {
        ChangeEnd::NewerSlot { slots, cleared } => {
            assert_eq!((&slots[..], *cleared), (stopping, after_clearing));
        }
        other => panic!("not stopped by a newer slot: {other:?}"),
    }
}

/// 문서를 읽을 수 없어도 봉투가 열리면 바이트를 그대로 옮긴다.
#[test]
fn a_slot_whose_document_cannot_be_read_is_kept() {
    let rig = rig_for(KeyTask::Change);
    rig.stored(|stored| stored.other_saves(1, b"not a document"));
    committed(run(&rig, KeyTask::Change).end);
    rig.stored(|stored| {
        stored.unlock(NEXT);
        assert_eq!(
            stored.open(1, None).as_deref(),
            Some(&b"not a document"[..])
        );
    });
    assert_eq!(writes(&rig), (1, 0));
}

/// 이 버전이 모르는 형식의 설정 문서.
const NEWER_DOCUMENT: &[u8] = b"[tasty_export]\nformat = \"tasty-settings\"\nversion = 99\n";

/// 더 새 판의 봉투는 손상된 것이 아니다. 손상된 칸이 함께 있어도 아무것도 비우지 않는다.
#[test]
fn a_newer_envelope_stops_the_change() {
    let newer = || Some(b"TSE1\x02newer".to_vec());
    for task in TASKS {
        let rig = rig_for(task);
        damage(&rig, 1);
        rig.stored(|stored| stored.set(2, newer()));
        let end = run(&rig, task).end;
        if task == KeyTask::StartOver {
            committed(end);
            continue;
        }
        assert_newer(&end, &[THREE], false);
        assert_eq!(writes(&rig), (0, 0));

        // 멈추게 한 칸을 모두 번호 순으로 준다. 봉투가 열리고 문서만 새 형식인 칸은 멈추게 하지 않는다.
        rig.stored(|stored| {
            stored.set(0, newer());
            stored.other_saves(1, NEWER_DOCUMENT);
        });
        assert_newer(&run(&rig, task).end, &[ONE, THREE], false);
        rig.stored(|stored| {
            stored.set(0, None);
            stored.set(2, None);
        });
        committed(run(&rig, task).end);
        assert_eq!(writes(&rig), (1, 0));
    }

    // 손상된 칸을 비우는 사이에 저장됐다.
    let rig = rig_for(KeyTask::Change);
    damage(&rig, 1);
    let cleanup = damaged(run(&rig, KeyTask::Change).end);
    let save = Next::After(Box::new(move |stored| stored.set(2, newer())));
    rig.hub.next(CLEAR[1], save);
    let end = clean(&rig, cleanup).end;
    assert_newer(&end, &[THREE], true);
    assert_eq!(writes(&rig), (0, 1));
    assert_eq!(rig.stored(|s| s.slots[2].payload.clone()), newer());
}

/// 비우는 사이에 바뀐 칸은 다시 읽은 것으로 처음부터 본다.
#[test]
fn slots_are_looked_at_again_after_clearing() {
    let start = || {
        let rig = rig_for(KeyTask::Change);
        damage(&rig, 1);
        damage(&rig, 2);
        let cleanup = damaged(run(&rig, KeyTask::Change).end);
        (rig, cleanup)
    };

    // 다른 기기가 정상 문서를 저장했으면 그 칸은 남는다.
    let (rig, cleanup) = start();
    let theirs = |stored: &mut Stored| stored.other_saves(1, &document("theirs"));
    rig.hub.next(CLEAR[1], Next::Before(Box::new(theirs)));
    let again = damaged(clean(&rig, cleanup).end);
    // 앞 칸에서 멈췄으므로 뒤 칸은 비우지 않았고 다시 묻는다.
    assert_eq!((again.slots(), again.cleared()), (&[THREE][..], false));
    assert_eq!(writes(&rig), (0, 1));
    committed(clean(&rig, again).end);
    rig.stored(|stored| {
        stored.unlock(NEXT);
        assert_eq!(stored.open(1, None), Some(document("theirs")));
    });

    // 다른 기기가 또 손상된 것을 넣었으면 그 세대로 다시 묻는다.
    let (rig, cleanup) = start();
    let broken = |stored: &mut Stored| stored.set(1, Some(b"XXXX\x01more".to_vec()));
    rig.hub.next(CLEAR[1], Next::Before(Box::new(broken)));
    let again = damaged(clean(&rig, cleanup).end);
    assert_eq!(again.slots(), [TWO, THREE]);
    assert_eq!(rig.hub.count(KEYS), 0);

    // 답을 잃었어도 읽어 보니 비워졌으면 이어 간다.
    let (rig, cleanup) = start();
    rig.hub.next(CLEAR[2], Next::LoseAnswer);
    rig.hub.next(CLEAR[2], Next::LoseAnswer);
    committed(clean(&rig, cleanup).end);

    // 비우고 답을 잃었는데 다시 보낸 것은 앞뒤가 맞지 않게 거절됐다. 다시 읽어 비운 줄 알고, 뒤의 실패와 함께 알린다.
    let rig = rig_for(KeyTask::Change);
    damage(&rig, 1);
    let cleanup = damaged(run(&rig, KeyTask::Change).end);
    rig.hub.next(CLEAR[1], Next::LoseAnswer);
    rig.hub
        .next(CLEAR[1], Next::Refuse(409, None, String::new()));
    rig.hub.next(KEYS, Next::Refuse(429, None, String::new()));
    let end = clean(&rig, cleanup).end;
    assert!(
        matches!(end, ChangeEnd::Failed { cleared: true, .. }),
        "{end:?}"
    );

    // 비운 뒤에 다른 기기가 암호를 바꿨다.
    let (rig, cleanup) = start();
    let sets = |stored: &mut Stored| {
        stored.set(1, None);
        stored.other_sets_password("their passphrase");
    };
    rig.hub.next(CLEAR[2], Next::After(Box::new(sets)));
    let end = clean(&rig, cleanup).end;
    let expected = matches!(
        end,
        ChangeEnd::Conflict {
            cleared: true,
            unsure: false,
            ..
        }
    );
    assert!(expected, "{end:?}");
    assert_eq!(rig.hub.count(KEYS), 0);

    // 비운 뒤에 옛 상태가 왔다.
    let (rig, cleanup) = start();
    let old = |stored: &mut Stored| stored.slots[0].generation = 1;
    rig.hub.next(CLEAR[2], Next::After(Box::new(old)));
    let end = clean(&rig, cleanup).end;
    assert!(
        matches!(
            end,
            ChangeEnd::Blocked {
                sent: false,
                cleared: true,
                ..
            }
        ),
        "{end:?}"
    );
    assert_eq!(rig.hub.count(KEYS), 0);
}

/// 비우기가 거절되고 다시 읽기는 됐으면 까닭과 함께 다시 묻는다.
#[test]
fn a_refused_clearing_is_asked_again_with_its_reason() {
    let rig = rig_for(KeyTask::Change);
    damage(&rig, 1);
    damage(&rig, 2);
    let cleanup = damaged(run(&rig, KeyTask::Change).end);
    assert_eq!(cleanup.failure(), None);
    rig.hub
        .next(CLEAR[1], Next::Refuse(429, None, String::new()));
    let again = damaged(clean(&rig, cleanup).end);
    assert_eq!(again.slots(), [TWO, THREE]);
    assert_eq!(
        (again.failure(), again.cleared()),
        (Some(Reason::Busy), false)
    );

    // 거절된 칸을 다른 기기가 비웠으면 남은 칸만 까닭 없이 묻는다.
    rig.hub
        .next(CLEAR[1], Next::Refuse(403, None, String::new()));
    let empties = Next::Before(Box::new(|stored: &mut Stored| stored.set(1, None)));
    rig.hub.next(OVERVIEW, empties);
    let last = damaged(clean(&rig, again).end);
    assert_eq!((last.slots(), last.failure()), (&[THREE][..], None));
    committed(clean(&rig, last).end);
}

/// 한 번의 정리에서 확인 읽기는 한 번이다. 뒤의 것은 정리한 뒤 꼭 하는 읽기로 알거나 모르는 채로 돌려준다.
#[test]
fn one_cleaning_confirms_only_once() {
    let rig = rig_for(KeyTask::Change);
    damage(&rig, 1);
    damage(&rig, 2);
    let cleanup = damaged(run(&rig, KeyTask::Change).end);
    for line in [CLEAR[1], CLEAR[2], KEYS] {
        rig.hub.next(line, Next::LoseAnswer);
        rig.hub.next(line, Next::LoseAnswer);
    }
    let before = rig.hub.count(OVERVIEW);
    let change = pending(clean(&rig, cleanup).end);
    assert!(change.cleared());
    // 첫 칸의 확인 하나와 정리한 뒤의 읽기 하나.
    assert_eq!(rig.hub.count(OVERVIEW) - before, 2);
    assert_eq!(writes(&rig), (2, 4));
    let (key, _, _) = committed(confirm(&rig.login, &change).end);
    assert_done(&rig, KeyTask::Change, key.as_ref());
}

/// 비우는 도중 확인받은 칸에 더 새 판이 저장됐다. 뒤의 칸은 비우지 않는다.
#[test]
fn a_newer_envelope_leaves_the_rest_uncleared() {
    let start = || {
        let rig = rig_for(KeyTask::Change);
        damage(&rig, 1);
        damage(&rig, 2);
        let cleanup = damaged(run(&rig, KeyTask::Change).end);
        (rig, cleanup)
    };
    let newer = || Some(b"TSE1\x02newer".to_vec());
    let (rig, cleanup) = start();
    let save = Next::Before(Box::new(move |stored| stored.set(1, newer())));
    rig.hub.next(CLEAR[1], save);
    let end = clean(&rig, cleanup).end;
    assert_newer(&end, &[TWO], false);
    assert_eq!((rig.hub.count(CLEAR[1]), rig.hub.count(CLEAR[2])), (1, 0));
    assert_eq!(rig.stored(|s| s.slots[1].payload.clone()), newer());
    assert_eq!(rig.hub.count(KEYS), 0);

    // 앞 칸을 비운 뒤 뒤 칸에 저장됐으면 승인한 세대가 아니라 Hub가 거절한다.
    let (rig, cleanup) = start();
    let save = Next::After(Box::new(move |stored| stored.set(2, newer())));
    rig.hub.next(CLEAR[1], save);
    let end = clean(&rig, cleanup).end;
    assert_newer(&end, &[THREE], true);
    assert_eq!(rig.stored(|s| s.slots[2].payload.clone()), newer());
    assert_eq!(rig.hub.count(KEYS), 0);
}

/// 비우기가 확실히 거절돼도, 이어서 다시 읽은 상태로 끝났으면 화면의 상태는 옛것이다.
#[test]
fn a_state_read_after_a_refused_clearing_is_read_again() {
    let rig = rig_for(KeyTask::Change);
    damage(&rig, 1);
    let cleanup = damaged(run(&rig, KeyTask::Change).end);
    rig.hub
        .next(CLEAR[1], Next::Refuse(403, None, String::new()));
    let save = |stored: &mut Stored| stored.set(2, Some(b"TSE1\x02newer".to_vec()));
    rig.hub.next(OVERVIEW, Next::Before(Box::new(save)));
    let end = clean(&rig, cleanup);
    assert_newer(&end.end, &[THREE], false);
    assert!(end.read_again);
}

/// 이 기기에 있던 데이터 키는 확정되지 않은 변경 뒤에도 그대로다.
#[test]
fn a_change_that_did_not_happen_keeps_the_old_key() {
    let other = || Next::Before(Box::new(|stored: &mut Stored| stored.set(2, None)));
    for nexts in [
        vec![other()],
        vec![Next::Cut, other()],
        vec![Next::Cut, Next::Cut],
        vec![Next::Refuse(429, None, String::new())],
    ] {
        let rig = rig_for(KeyTask::Change);
        let snapshot = unlocked(&rig, &rig.snapshot());
        let key = || rig.device.store.state().items.get(&Item::DataKey).cloned();
        let before = key();
        assert!(before.is_some());
        for next in nexts {
            rig.hub.next(KEYS, next);
        }
        let end = rig.run(operation(&rig, &snapshot, KeyTask::Change)).end;
        assert!(!matches!(end, ChangeEnd::Committed { .. }), "{end:?}");
        assert_eq!(key(), before, "{end:?}");
        assert_eq!(shapes(&rig.snapshot())[0], "first");
    }
}

/// 암호를 계산하는 동안 로그아웃하면 보내지 않는다. 데이터 키만 지우고 로그인은 남은 로그아웃도 같다.
#[test]
fn signing_out_while_the_password_is_checked_sends_nothing() {
    for login_stays in [false, true] {
        let rig = rig_for(KeyTask::Change);
        let snapshot = unlocked(&rig, &rig.snapshot());
        let operation = operation(&rig, &snapshot, KeyTask::Change);
        let (held, holding) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        rig.device.before(Op::Delete, Item::DataKey, move || {
            held.send(()).ok();
            // 시험이 먼저 끝나면 풀린다.
            released.recv().ok();
        });
        if login_stays {
            rig.device.fail(Op::Delete, Item::Login, denied());
        }
        let signed_out = answer(|done| {
            rig.device
                .account
                .sign_out(&rig.login, done)
                .expect("a thread");
        });
        holding
            .recv_timeout(WAIT)
            .expect("the key is being deleted");
        // 로그아웃이 키를 지우기 전이라 작업은 시작되고, 기록을 기다린 뒤 암호를 계산한다.
        let ended = rig.begin_run(operation);
        tasty_utils::time::sleep(Duration::from_millis(200));
        assert!(ended.try_recv().is_err(), "the work has not been dropped");
        release.send(()).expect("the key store waits");
        assert!(matches!(wait(&ended).end, ChangeEnd::Dropped));
        let end = wait(&signed_out);
        assert_eq!(
            matches!(end, SignOutEnd::LoginKept { .. }),
            login_stays,
            "{end:?}"
        );
        assert_eq!(writes(&rig), (0, 0));
    }
}

/// 이 기기가 더 새 키 상태를 안 뒤에는 앞의 상태로 만든 작업을 보내지 않는다.
#[test]
fn an_operation_from_before_a_key_change_sends_nothing() {
    for task in TASKS {
        let rig = rig_for(task);
        let operation = operation(&rig, &rig.snapshot(), task);
        rig.stored(|stored| stored.other_sets_password("their passphrase"));
        rig.snapshot();
        let end = rig.run(operation);
        let expected = matches!(end.end, ChangeEnd::NotSent { cleared: false });
        assert!(expected && end.read_again, "{task:?} {end:?}");
        assert_eq!(writes(&rig), (0, 0));
    }
}

/// 갱신만 하려고 읽은 목록에서 키 상태가 달라졌으면 다시 읽게 하고, 같은 상태로 만든 작업을 또 보내지 않는다.
#[test]
fn a_key_change_seen_while_refreshing_stops_the_next_operation() {
    for task in TASKS {
        let rig = rig_for(task);
        let snapshot = rig.snapshot();
        let [first, second] = [(); 2].map(|()| operation(&rig, &snapshot, task));
        rig.stored(|stored| stored.other_sets_password("their passphrase"));
        rig.hub.expire_access();
        rig.hub.next(TOKEN, Next::LoseAnswer);
        rig.hub.next(TOKEN, Next::LoseAnswer);
        let end = rig.run(first);
        let failed = matches!(end.end, ChangeEnd::Failed { cleared: false, .. });
        assert!(failed && end.read_again, "{task:?} {end:?}");
        assert_eq!(writes(&rig), (1, 0));
        let end = rig.run(second);
        assert!(
            matches!(end.end, ChangeEnd::NotSent { cleared: false }) && end.read_again,
            "{task:?} {end:?}"
        );
        assert_eq!(writes(&rig), (1, 0));
    }
}

/// 거절된 답과 확인하려고 읽은 상태에서 키 상태가 달라진 것을 본 뒤에도 같다.
#[test]
fn keys_seen_in_any_answer_stop_the_next_operation() {
    for task in TASKS {
        for lost in [false, true] {
            let rig = rig_for(task);
            let snapshot = rig.snapshot();
            let [first, second] = [(); 2].map(|()| operation(&rig, &snapshot, task));
            let theirs = Next::Before(Box::new(|stored| {
                stored.other_sets_password("their passphrase");
            }));
            if lost {
                rig.hub.next(KEYS, Next::Cut);
                rig.hub.next(KEYS, Next::Cut);
                rig.hub.next(OVERVIEW, theirs);
            } else {
                rig.hub.next(KEYS, theirs);
            }
            let end = rig.run(first).end;
            assert!(
                matches!(end, ChangeEnd::Conflict { .. }),
                "{task:?} {end:?}"
            );
            let sent = writes(&rig);
            let end = rig.run(second);
            assert!(
                matches!(end.end, ChangeEnd::NotSent { cleared: false }) && end.read_again,
                "{task:?} {end:?}"
            );
            assert_eq!(writes(&rig), sent, "{task:?} {lost}");
        }
    }
}

/// 비운 뒤 상태를 읽지 못하면 변경을 보내지 않는다.
#[test]
fn a_change_is_not_sent_when_the_state_after_clearing_is_unknown() {
    let start = || {
        let rig = rig_for(KeyTask::Change);
        damage(&rig, 1);
        let cleanup = damaged(run(&rig, KeyTask::Change).end);
        (rig, cleanup)
    };
    let sorted = |cleaned: Cleaned| match cleaned.finished.end {
        ChangeEnd::ClearFailed {
            reason,
            login_ended,
            cleared,
            left,
        } => {
            let slot = cleaned.unknown.map(|unknown| unknown.slot);
            assert!(slot.is_none_or(|slot| slot == TWO), "{slot:?}");
            assert_eq!(left.slots(), [TWO]);
            assert_eq!((left.cleared(), left.failure()), (cleared, Some(reason)));
            (reason, slot.is_some(), login_ended, cleared)
        }
        other => panic!("another end: {other:?}"),
    };

    // 비웠는데 목록을 읽지 못했다. 더 비울 칸이 없으므로 다시 묻지 않는다.
    let (rig, cleanup) = start();
    rig.hub
        .next(OVERVIEW, Next::Refuse(429, None, String::new()));
    let end = cleaned(&rig, cleanup);
    assert!(!end.finished.read_again && end.unknown.is_none());
    let failed = matches!(
        end.finished.end,
        ChangeEnd::Failed {
            reason: Reason::Busy,
            cleared: true
        }
    );
    assert!(failed, "{:?}", end.finished.end);
    assert_eq!(writes(&rig), (0, 1));

    // 비웠는데 읽다가 만료됐다.
    let (rig, cleanup) = start();
    expire_at(&rig, OVERVIEW);
    let end = clean(&rig, cleanup).end;
    assert!(
        matches!(end, ChangeEnd::LoginEnded { cleared: true }),
        "{end:?}"
    );

    // 비웠는지 모르고 읽지도 못했다. 읽기는 한 번에서 멈춘다.
    let (rig, cleanup) = start();
    rig.hub.next(CLEAR[1], Next::Cut);
    rig.hub.next(CLEAR[1], Next::Cut);
    rig.hub
        .next(OVERVIEW, Next::Refuse(429, None, String::new()));
    let before = rig.hub.count(OVERVIEW);
    let end = cleaned(&rig, cleanup);
    assert_eq!(sorted(end), (Reason::Server, true, false, false));
    assert_eq!(rig.hub.count(OVERVIEW) - before, 1);
    assert_eq!(rig.hub.count(KEYS), 0);

    // Hub가 기다리라고 했으면 읽지 않는다.
    let (rig, cleanup) = start();
    let before = rig.hub.count(OVERVIEW);
    rig.hub
        .next(CLEAR[1], Next::Refuse(429, Some(30), String::new()));
    let end = cleaned(&rig, cleanup);
    assert_eq!(sorted(end), (Reason::Busy, false, false, false));
    assert_eq!(rig.hub.count(OVERVIEW), before);

    // 확인하다가 만료됐다.
    let (rig, cleanup) = start();
    rig.hub.next(CLEAR[1], Next::Cut);
    rig.hub.next(CLEAR[1], Next::Cut);
    expire_at(&rig, OVERVIEW);
    let end = cleaned(&rig, cleanup);
    assert_eq!(sorted(end), (Reason::Server, true, true, false));

    // 처음부터 만료됐다.
    let (rig, cleanup) = start();
    expire_at(&rig, CLEAR[1]);
    let end = clean(&rig, cleanup).end;
    assert!(
        matches!(end, ChangeEnd::LoginEnded { cleared: false }),
        "{end:?}"
    );
    assert_eq!(rig.hub.count(KEYS), 0);
}

/// 답을 잃은 비우기는 다시 읽은 칸이 그대로여도 늦게 적용될 수 있으므로 어느 칸을 어떤 상태에서 비우려 했는지 함께 준다. 비운 것이
/// 보이거나 되지 않은 것이 확실하면 주지 않는다.
#[test]
fn a_clear_whose_answer_was_lost_names_its_slot() {
    for (next, applied) in [
        (Some(Next::Cut), false),
        (Some(Next::LoseAnswer), true),
        (Some(Next::Refuse(400, None, String::new())), false),
        (None, true),
    ] {
        let rig = rig_for(KeyTask::Change);
        damage(&rig, 1);
        let lost = matches!(next, Some(Next::Cut));
        let cleanup = damaged(run(&rig, KeyTask::Change).end);
        let sent = cleanup.snapshot().mark();
        if let Some(next) = next {
            rig.hub.next(CLEAR[1], next);
        }
        if lost {
            rig.hub.next(CLEAR[1], Next::Cut);
        }
        let Cleaned {
            finished, unknown, ..
        } = cleaned(&rig, cleanup);
        if applied {
            assert!(
                matches!(finished.end, ChangeEnd::Committed { .. }),
                "{finished:?}"
            );
            assert_eq!(unknown, None);
            continue;
        }
        assert!(!damaged(finished.end).cleared());
        assert_eq!(unknown, lost.then_some(UnknownClear { slot: TWO, sent }));
        if let Some(unknown) = unknown {
            assert!(!unknown.sent.is_cleared_in(&rig.snapshot(), TWO));
            rig.stored(|stored| stored.set(1, None));
            assert!(unknown.sent.is_cleared_in(&rig.snapshot(), TWO));
        }
    }
}

/// 비운 뒤의 상태가 이 컴퓨터가 비운 것만으로 달라졌는지 견준다. 비웠는지 모르는 칸도 같다. 다른 칸이나 계정 리비전, 키가 더
/// 바뀌었거나 비운 칸이 그 뒤에 또 바뀌었으면 아니다.
#[test]
fn only_what_was_cleared_here_explains_the_difference() {
    type Change = fn(&mut Stored);
    let others: [(Change, bool); 6] = [
        (|_| {}, true),
        (|stored| stored.set(2, None), false),
        (|stored| stored.set(1, None), false),
        (|stored| stored.revision += 1, false),
        (|stored| stored.other_sets_password(PASSWORD), false),
        // 리비전이 맞아도 키 세대가 다르면 아니다.
        (
            |stored| {
                stored.other_sets_password(PASSWORD);
                stored.revision -= 1;
            },
            false,
        ),
    ];
    for lost in [false, true] {
        for (at, (change, expected)) in others.into_iter().enumerate() {
            let rig = rig_for(KeyTask::Change);
            damage(&rig, 1);
            let before = rig.snapshot();
            let cleanup = damaged(run(&rig, KeyTask::Change).end);
            if lost {
                rig.hub.next(CLEAR[1], Next::Cut);
                rig.hub.next(CLEAR[1], Next::Cut);
            }
            rig.hub.next(KEYS, Next::Refuse(400, None, String::new()));
            let own = cleaned(&rig, cleanup).own;
            assert_eq!(own.any_done(), !lost);
            if lost {
                assert!(!own.explain(&before, &rig.snapshot()), "nothing changed");
                rig.stored(|stored| stored.set(1, None));
            }
            rig.stored(change);
            let now = rig.snapshot();
            assert_eq!(own.explain(&before, &now), expected, "{lost} {at}");
            assert!(!OwnClears::default().explain(&before, &now));
        }
    }
}

/// 답을 잃은 칸을 비워지기 전에 다른 기기가 저장했으면 이 컴퓨터가 비운 것이 아니다.
#[test]
fn a_slot_saved_elsewhere_is_not_a_clearing_made_here() {
    let rig = rig_for(KeyTask::Change);
    damage(&rig, 1);
    let before = rig.snapshot();
    let cleanup = damaged(run(&rig, KeyTask::Change).end);
    rig.hub.next(CLEAR[1], Next::Cut);
    rig.hub.next(CLEAR[1], Next::Cut);
    let own = cleaned(&rig, cleanup).own;
    rig.stored(|stored| stored.other_saves(1, b"theirs"));
    let now = rig.snapshot();
    assert_eq!(now.revision(), before.revision() + 1);
    assert!(!own.explain(&before, &now));
}

/// 두 번에 나누어 비운 칸은 더해야 설명된다. 비운 것이 확실한 칸이 있었다는 것도 남는다.
#[test]
fn clearings_made_one_after_another_are_added() {
    let rig = rig_for(KeyTask::Change);
    damage(&rig, 0);
    damage(&rig, 1);
    let before = rig.snapshot();
    let cleanup = damaged(run(&rig, KeyTask::Change).end);
    rig.hub.next(CLEAR[0], Next::Cut);
    rig.hub.next(CLEAR[0], Next::Cut);
    let first = cleaned(&rig, cleanup).own;
    rig.stored(|stored| stored.set(0, None));
    let cleanup = damaged(run(&rig, KeyTask::Change).end);
    rig.hub.next(KEYS, Next::Refuse(400, None, String::new()));
    let second = cleaned(&rig, cleanup).own;
    let now = rig.snapshot();
    assert_eq!((first.any_done(), second.any_done()), (false, true));
    for (mut own, later) in [(first.clone(), second.clone()), (second, first)] {
        assert!(!own.explain(&before, &now));
        own.add(later);
        assert!(own.any_done());
        assert!(own.explain(&before, &now));
    }
}

/// 비우다 멈춘 자리에서 이어 간다. 확인받은 세대만 비우고, 그사이 바뀐 칸은 남긴다.
#[test]
fn a_stopped_clearing_goes_on_with_what_was_agreed() {
    let stopped = |fail: &dyn Fn(&Rig)| {
        let rig = rig_for(KeyTask::Change);
        damage(&rig, 1);
        damage(&rig, 2);
        let cleanup = damaged(run(&rig, KeyTask::Change).end);
        fail(&rig);
        let ChangeEnd::ClearFailed { left, .. } = clean(&rig, cleanup).end else {
            panic!("it was not stopped");
        };
        (rig, left)
    };
    let refuse = || Next::Refuse(429, Some(30), String::new());

    // 둘째 칸에서 멈췄다.
    let (rig, left) = stopped(&|rig| rig.hub.next(CLEAR[2], refuse()));
    assert_eq!((left.slots(), left.cleared()), (&[THREE][..], true));
    let (key, _, _) = committed(clean(&rig, left).end);
    assert_done(&rig, KeyTask::Change, key.as_ref());
    assert_eq!(rig.hub.count(CLEAR[1]), 1);

    // 멈춘 사이에 다른 기기가 그 칸에 저장했다.
    let (rig, left) = stopped(&|rig| rig.hub.next(CLEAR[1], refuse()));
    assert_eq!((left.slots(), left.cleared()), (&[TWO, THREE][..], false));
    rig.stored(|stored| stored.other_saves(1, &document("theirs")));
    let again = damaged(clean(&rig, left).end);
    assert_eq!(again.slots(), [THREE]);
    committed(clean(&rig, again).end);
    rig.stored(|stored| {
        stored.unlock(NEXT);
        assert_eq!(stored.open(1, None), Some(document("theirs")));
    });
}

/// 묻는 동안 이미 비워진 칸도 이 컴퓨터가 비우려던 것이므로, 그 뒤의 상태를 남의 변경으로 보지 않는다.
#[test]
fn a_slot_found_empty_before_the_clearing_is_explained() {
    let rig = rig_for(KeyTask::Change);
    damage(&rig, 1);
    damage(&rig, 2);
    let before = rig.snapshot();
    let cleanup = damaged(run(&rig, KeyTask::Change).end);
    rig.stored(|stored| stored.set(1, None));
    rig.snapshot();
    rig.hub.next(KEYS, Next::Refuse(400, None, String::new()));
    let own = cleaned(&rig, cleanup).own;
    assert_eq!(writes(&rig), (1, 1));
    assert!(own.any_done() && own.explain(&before, &rig.snapshot()));
}

/// 묻는 동안 다른 변경을 이미 보았어도, 물은 세대 그대로인 칸은 한 번에 비우고 이어 간다. 그사이 바뀐 칸은 비우지 않고 다시 묻는다.
#[test]
fn a_change_seen_while_asking_does_not_stop_the_clearing() {
    let start = || {
        let rig = rig_for(KeyTask::Change);
        damage(&rig, 1);
        damage(&rig, 2);
        let cleanup = damaged(run(&rig, KeyTask::Change).end);
        (rig, cleanup)
    };
    let (rig, cleanup) = start();
    rig.stored(|stored| stored.other_saves(0, &document("theirs")));
    rig.snapshot();
    committed(clean(&rig, cleanup).end);
    assert_eq!(writes(&rig), (1, 2));
    rig.stored(|stored| {
        stored.unlock(NEXT);
        assert_eq!(stored.open(0, None), Some(document("theirs")));
    });

    let (rig, cleanup) = start();
    damage(&rig, 1);
    rig.snapshot();
    let again = damaged(clean(&rig, cleanup).end);
    assert_eq!((again.slots(), again.cleared()), (&[TWO][..], true));
    assert_eq!(writes(&rig), (0, 1));

    // 암호가 바뀌었거나 읽지 못하면 아무것도 비우지 않는다.
    let (rig, cleanup) = start();
    rig.stored(|stored| {
        stored.set(1, None);
        stored.set(2, None);
        stored.other_sets_password("their passphrase");
    });
    rig.snapshot();
    let end = clean(&rig, cleanup).end;
    let moved = matches!(
        end,
        ChangeEnd::Conflict {
            cleared: false,
            unsure: false,
            ..
        }
    );
    assert!(moved, "{end:?}");
    assert_eq!(writes(&rig), (0, 0));

    let (rig, cleanup) = start();
    rig.stored(|stored| stored.other_saves(0, &document("theirs")));
    rig.snapshot();
    rig.hub
        .next(OVERVIEW, Next::Refuse(429, None, String::new()));
    let ChangeEnd::ClearFailed { left, .. } = clean(&rig, cleanup).end else {
        panic!("it was not stopped");
    };
    assert_eq!((left.slots(), left.cleared()), (&[TWO, THREE][..], false));
    assert_eq!(writes(&rig), (0, 0));
    committed(clean(&rig, left).end);
}

/// 비우다 키 저장소가 막히면 남은 칸을 주지 않는다. 비운 칸과 비웠는지 모르는 칸은 말한다.
#[test]
fn a_blocked_key_store_ends_the_clearing() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum First {
        Cleared,
        Lost,
        /// 그 칸이 바뀌어 있었다.
        Moved,
    }
    for first in [First::Cleared, First::Lost, First::Moved] {
        // 암호가 꺼진 뒤에도 지우지 못한 키가 있다. 다른 기기가 암호를 켜야 그 키를 읽는다.
        let rig = rig_for(KeyTask::Change);
        unlocked(&rig, &rig.snapshot());
        rig.stored(Stored::other_turns_password_off);
        rig.device.fail(Op::Delete, Item::DataKey, denied());
        damage(&rig, 1);
        damage(&rig, 2);
        let cleanup = damaged(run(&rig, KeyTask::Enable).end);
        rig.device.fail(Op::Get, Item::DataKey, denied());
        let sets = |stored: &mut Stored| {
            stored.set(1, None);
            stored.set(2, None);
            stored.other_sets_password("their passphrase");
        };
        rig.hub.next(OVERVIEW, Next::Before(Box::new(sets)));
        match first {
            First::Cleared => {}
            First::Lost => {
                rig.hub.next(CLEAR[1], Next::Cut);
                rig.hub.next(CLEAR[1], Next::Cut);
            }
            First::Moved => {
                let theirs = |stored: &mut Stored| stored.other_saves(1, &document("theirs"));
                rig.hub.next(CLEAR[1], Next::Before(Box::new(theirs)));
            }
        }
        let end = cleaned(&rig, cleanup);
        let slot = end.unknown.map(|unknown| unknown.slot);
        assert_eq!(slot, (first == First::Lost).then_some(TWO), "{first:?}");
        let expected = match &end.finished.end {
            ChangeEnd::KeyStore { error, cleared } => {
                *error == denied() && *cleared == (first == First::Cleared)
            }
            _ => false,
        };
        assert!(expected, "{first:?} {:?}", end.finished.end);
        assert_eq!(rig.hub.count(KEYS), 0);
    }
}

/// 복구 키를 시험하는 것은 요청도 이 기기의 키도 남기지 않는다.
#[test]
fn a_recovery_key_is_tried_without_changing_anything() {
    let rig = rig_for(KeyTask::Recover);
    let right = rig.stored(|stored| stored.recovery_key.clone());
    let right = right.expect("a recovery key");
    let snapshot = rig.snapshot();
    let before = rig.hub.count(OVERVIEW);
    assert!(snapshot.opens_with(&right));
    rig.stored(|stored| stored.other_sets_password("their passphrase"));
    assert_eq!(rig.hub.count(OVERVIEW), before);
    let theirs = rig.stored(|stored| stored.recovery_key.clone());
    assert!(!snapshot.opens_with(&theirs.expect("another key")));
    assert!(!rig.snapshot().opens_with(&right));
    assert_eq!(writes(&rig), (0, 0));
    assert!(!rig.device.has(Item::DataKey));
    // 암호를 켜지 않은 상태에는 열 것이 없다.
    assert!(!rig_for(KeyTask::Enable).snapshot().opens_with(&right));
}

/// 여섯 작업의 끝이 같은 표를 쓴다. 확정이 아니면 새 복구 키가 결과에 없고 이 기기의 키도 그대로다.
#[test]
fn each_task_tells_what_happened_to_the_request() {
    let other = || {
        Next::Before(Box::new(|stored: &mut Stored| {
            stored.set(2, None);
        }))
    };
    let refuse = |status| Next::Refuse(status, None, String::new());
    for task in TASKS {
        for with_damage in [false, true] {
            // 손상된 칸을 비우고 이어 간 작업은 `cleared`만 다르다.
            let with_damage = with_damage && task != KeyTask::StartOver;
            let ended = |nexts: Vec<Next>| {
                let rig = rig_for(task);
                if with_damage {
                    damage(&rig, 1);
                }
                let mut end = None;
                let operation = operation(&rig, &rig.snapshot(), task);
                for next in nexts {
                    rig.hub.next(KEYS, next);
                }
                if with_damage {
                    let cleanup = damaged(rig.run(operation).end);
                    end.replace(clean(&rig, cleanup));
                } else {
                    end.replace(rig.run(operation));
                }
                assert!(!rig.device.has(Item::DataKey));
                (rig, end.expect("an end").end)
            };
            let puts = |rig: &Rig| rig.hub.count(KEYS);

            let (rig, end) = ended(vec![other()]);
            assert!(
                matches!(end, ChangeEnd::Conflict { cleared, unsure: false, .. } if cleared == with_damage),
                "{task:?} {end:?}"
            );
            assert_eq!(puts(&rig), 1);

            // 키 세대가 그대로라, 응답을 잃었어도 되지 않은 것이 확실하다.
            let (rig, end) = ended(vec![Next::Cut, other()]);
            assert!(
                matches!(end, ChangeEnd::Conflict { cleared, unsure: false, .. } if cleared == with_damage),
                "{task:?} {end:?}"
            );
            assert_eq!(puts(&rig), 2);

            let (_, end) = ended(vec![Next::Cut, Next::Cut]);
            assert!(
                matches!(end, ChangeEnd::Unchanged { cleared, pending: Some(_) } if cleared == with_damage),
                "{task:?} {end:?}"
            );
            let (_, end) = ended(vec![refuse(409)]);
            assert!(
                matches!(end, ChangeEnd::Unchanged { pending: None, .. }),
                "{task:?} {end:?}"
            );

            let (rig, end) = ended(vec![refuse(429)]);
            assert!(
                matches!(
                    end,
                    ChangeEnd::Failed { reason: Reason::Busy, cleared } if cleared == with_damage
                ),
                "{task:?} {end:?}"
            );
            assert_eq!(puts(&rig), 1);
        }
    }
}

/// 바뀐 것이 없음이 확실하면 다시 읽지 않는다. 손상된 칸을 이미 비웠으면 바뀐 것이 있다.
#[test]
fn a_certain_failure_reads_again_only_after_a_clearing() {
    for with_damage in [false, true] {
        let rig = rig_for(KeyTask::Change);
        if with_damage {
            damage(&rig, 1);
        }
        rig.hub.next(KEYS, Next::Refuse(429, None, String::new()));
        let mut end = run(&rig, KeyTask::Change);
        if with_damage {
            end = clean(&rig, damaged(end.end));
        }
        assert!(
            matches!(end.end, ChangeEnd::Failed { cleared, .. } if cleared == with_damage),
            "{end:?}"
        );
        assert_eq!(end.read_again, with_damage);
    }
}

/// 결과를 모르면 한 번만 확인하고, 그래도 모르면 변경을 준다. 나중에 확인하면 읽기만으로 확정된다.
#[test]
fn an_unknown_end_is_confirmed_later_by_reading_only() {
    for task in TASKS {
        let rig = rig_for(task);
        let operation = operation(&rig, &rig.snapshot(), task);
        rig.hub.next(KEYS, Next::LoseAnswer);
        rig.hub.next(KEYS, Next::LoseAnswer);
        for _ in 0..2 {
            rig.hub
                .next(OVERVIEW, Next::Refuse(429, None, String::new()));
        }
        let before = rig.hub.count(OVERVIEW);
        let end = rig.run(operation);
        assert!(!end.read_again);
        let first = pending(end.end);
        assert_eq!(rig.hub.count(OVERVIEW) - before, 1, "{task:?}");
        assert_eq!((first.task(), first.account_id()), (task, account(1)));
        assert_eq!((first.reason(), first.login_ended()), (Reason::Busy, false));
        assert_eq!(first.can_be_dismissed(), password_after(task).is_none());
        let name = first.profile().and_then(|p| p.display_name.clone());
        assert_eq!(name.as_deref(), Some("mina"));
        assert!(!rig.device.has(Item::DataKey));

        // 또 모르면 같은 변경이다.
        let second = pending(confirm(&rig.login, &first).end);
        let (key, _, blocked) = committed(confirm(&rig.login, &second).end);
        assert!(!blocked);
        assert_done(&rig, task, key.as_ref());
        assert_eq!(rig.device.has(Item::DataKey), key.is_some());
        // 같은 요청을 라이브러리가 한 번 다시 보낸 것뿐이다.
        assert_eq!(writes(&rig), (2, 0));
        let expected = if task == KeyTask::StartOver {
            "Empty"
        } else {
            "first"
        };
        assert_eq!(shapes(&rig.snapshot())[0], expected);
    }
}

/// 확인하기 전에 다른 기기가 바꿨다. 보낼 때 응답을 잃은 것을 잊지 않는다.
#[test]
fn a_change_overtaken_before_it_was_confirmed_is_unsure() {
    let rig = rig_for(KeyTask::Change);
    let operation = operation(&rig, &rig.snapshot(), KeyTask::Change);
    rig.hub.next(KEYS, Next::LoseAnswer);
    rig.hub.next(KEYS, Next::LoseAnswer);
    rig.hub
        .next(OVERVIEW, Next::Refuse(503, None, String::new()));
    let change = pending(rig.run(operation).end);
    rig.stored(|stored| {
        stored.unlock(NEXT);
        stored.other_sets_password("their passphrase");
    });
    let end = confirm(&rig.login, &change).end;
    let expected = matches!(
        end,
        ChangeEnd::Conflict {
            cleared: false,
            unsure: true,
            ..
        }
    );
    assert!(expected, "{end:?}");
    assert!(!rig.device.has(Item::DataKey));

    // 계정이 맞지 않아 거절된 뒤 읽지 못했으면 적용되지 않은 것이 확실하다.
    let rig = rig_for(KeyTask::Change);
    let operation = self::operation(&rig, &rig.snapshot(), KeyTask::Change);
    rig.hub
        .next(KEYS, Next::Before(Box::new(|stored| stored.set(2, None))));
    for _ in 0..2 {
        rig.hub
            .next(OVERVIEW, Next::Refuse(503, None, String::new()));
    }
    let end = rig.run(operation).end;
    let expected = matches!(
        end,
        ChangeEnd::Refused {
            reason: Reason::Server,
            login_ended: false,
            cleared: false,
            ..
        }
    );
    assert!(expected, "{end:?}");
}

/// Hub가 기다리라고 했으면 스스로 확인하지 않는다.
#[test]
fn a_hub_that_asks_to_wait_is_not_asked_again() {
    let rig = rig_for(KeyTask::Enable);
    let operation = operation(&rig, &rig.snapshot(), KeyTask::Enable);
    rig.hub
        .next(KEYS, Next::Refuse(503, Some(30), String::new()));
    let before = rig.hub.count(OVERVIEW);
    let change = pending(rig.run(operation).end);
    assert_eq!(rig.hub.count(OVERVIEW), before);
    // 사용자가 누른 확인은 한다.
    let end = confirm(&rig.login, &change).end;
    assert!(
        matches!(end, ChangeEnd::Unchanged { cleared: false, .. }),
        "{end:?}"
    );
    assert_eq!(rig.hub.count(OVERVIEW), before + 1);
}

/// 확인하기 전에 로그인이 만료됐다. 같은 계정으로 다시 로그인하면 읽기만으로 확정되고, 다른 계정이면 요청하지 않는다.
#[test]
fn a_change_outlives_the_login_that_sent_it() {
    for task in [KeyTask::Enable, KeyTask::Disable] {
        let rig = rig_for(task);
        let operation = operation(&rig, &rig.snapshot(), task);
        rig.hub.next(KEYS, Next::LoseAnswer);
        expire_at(&rig, KEYS);
        let change = pending(rig.run(operation).end);
        assert!(change.login_ended());
        let sent = rig.hub.settings_requests("");

        // 표시 이름과 서비스가 같아도 다른 계정이다.
        let other = sign_in(&rig.device, &rig.hub, account(2));
        let end = confirm(&other, &change);
        let still = pending(end.end);
        assert_eq!((still.account_id(), still.task()), (account(1), task));
        // 여전히 다시 로그인해야 확인할 수 있다.
        assert!(still.login_ended());
        assert_eq!(still.reason(), change.reason());
        assert_eq!(rig.hub.settings_requests(""), sent);
        assert!(!rig.device.has(Item::DataKey));

        rig.stored(|stored| stored.name = json!("another name"));
        let login = sign_in(&rig.device, &rig.hub, account(1));
        let puts = rig.hub.settings_requests("PUT");
        let (key, kept, _) = committed(confirm(&login, &change).end);
        assert_done(&rig, task, key.as_ref());
        assert_eq!(kept.record, RecordWrite::Written);
        assert_eq!(rig.device.has(Item::DataKey), key.is_some());
        assert_eq!(rig.hub.settings_requests("PUT"), puts);
    }

    // 보내기 전에 만료됐으면 바뀐 것이 없다.
    let rig = rig_for(KeyTask::Enable);
    let operation = operation(&rig, &rig.snapshot(), KeyTask::Enable);
    expire_at(&rig, KEYS);
    let end = rig.run(operation).end;
    assert!(
        matches!(end, ChangeEnd::LoginEnded { cleared: false }),
        "{end:?}"
    );
}

/// 키 상태는 보낸 것인데 칸만 옛것이다. 암호를 켠 변경은 확정이라 복구 키를 주고, 끈 변경은 막힌 상태다.
#[test]
fn new_keys_with_older_slots_still_give_the_recovery_key() {
    let old = || {
        Next::LoseAfter(Box::new(|stored: &mut Stored| {
            stored.slots[0].generation = 1;
            stored.slots[0].payload = Some(b"TSP1\x01old".to_vec());
        }))
    };
    let rig = rig_for(KeyTask::Enable);
    let operation = operation(&rig, &rig.snapshot(), KeyTask::Enable);
    rig.hub.next(KEYS, Next::LoseAnswer);
    rig.hub.next(KEYS, old());
    let (key, kept, blocked) = committed(rig.run(operation).end);
    assert!(key.is_some() && blocked);
    assert_eq!(kept.storage, Some(Storage::System));
    // 확정한 세대를 기억하므로 옛 칸은 열리지 않는다.
    assert_eq!(rig.generations(), [Some(2); 3]);
    assert_eq!(shapes(&rig.snapshot())[0], "Older");

    let rig = rig_for(KeyTask::Disable);
    let operation = self::operation(&rig, &rig.snapshot(), KeyTask::Disable);
    rig.hub.next(KEYS, Next::LoseAnswer);
    rig.hub.next(KEYS, old());
    let end = rig.run(operation).end;
    assert!(
        matches!(
            end,
            ChangeEnd::Blocked {
                sent: true,
                cleared: false,
                pending: Some(_)
            }
        ),
        "{end:?}"
    );
    assert_eq!(rig.generations(), [Some(2); 3]);
}

/// 확정된 뒤에는 이 컴퓨터에 두지 못해도 변경은 끝난 일이고 복구 키가 나온다. 키 저장소를 기다리지도 않는다.
#[test]
fn the_recovery_key_does_not_wait_for_this_computer() {
    let start = || {
        let rig = rig_for(KeyTask::Enable);
        let operation = operation(&rig, &rig.snapshot(), KeyTask::Enable);
        (rig, operation)
    };
    let kept_after = |end: ChangeEnd, rig: &Rig| {
        let ChangeEnd::Committed { new_key, kept, .. } = end else {
            panic!("not committed: {end:?}");
        };
        let recovery_key = new_key.as_ref().and_then(NewKey::recovery_key);
        assert_done(rig, KeyTask::Enable, recovery_key);
        kept
    };

    let (rig, operation) = start();
    let (release, released) = mpsc::channel::<()>();
    rig.device.before(Op::Set, Item::DataKey, move || {
        // 시험이 먼저 끝나면 풀린다.
        released.recv().ok();
    });
    rig.device.fail(Op::Set, Item::DataKey, denied());
    let kept = kept_after(rig.run(operation).end, &rig);
    assert!(kept.poll().is_none(), "the key store has not answered");
    release.send(()).expect("the key store waits");
    let kept = kept.wait().expect("the worker").expect("signed in");
    assert_eq!(kept.storage, Some(Storage::MemoryNoKeyStore(denied())));
    // 이번 실행에서는 메모리의 키로 열린다.
    assert_eq!(shapes(&rig.snapshot())[0], "first");
    assert_eq!(rig.hub.count(KEYS), 1);

    // 기록을 쓰지 못하면 키도 저장소에 두지 않는다.
    let (rig, operation) = start();
    let unblock = rig.device.block_record();
    let kept = kept_after(rig.run(operation).end, &rig);
    let kept = kept.wait().expect("the worker").expect("signed in");
    assert!(matches!(kept.storage, Some(Storage::MemoryNoRecord(_))));
    assert_ne!(kept.record, RecordWrite::Written);
    assert!(!rig.device.has(Item::DataKey));
    assert_eq!(shapes(&rig.snapshot())[0], "first");
    assert_eq!(rig.hub.count(KEYS), 1);
    unblock();
}

/// 확정된 뒤 이 컴퓨터에 두기 전에 꺼졌다. 다음 실행은 새 암호로 열리는 잠긴 계정이거나 평문이다.
#[test]
fn a_change_that_was_not_kept_opens_with_the_password_next_time() {
    for task in TASKS {
        let rig = rig_for(task);
        let operation = operation(&rig, &rig.snapshot(), task);
        let before = rig.device.disk();
        committed(rig.run(operation).end);
        let device = Device::at_from_disk(&rig.hub.url, &before);
        let login = crate::tests::sign_in::opened_login(&device);
        let next = Rig {
            hub: rig.hub.clone(),
            device,
            login,
        };
        let snapshot = next.snapshot();
        let empty = task == KeyTask::StartOver;
        let Some(password) = password_after(task) else {
            assert_eq!(shapes(&snapshot)[0], if empty { "Empty" } else { "first" });
            continue;
        };
        assert_eq!(shapes(&snapshot)[0], "Locked", "{task:?}");
        let target = snapshot.to_unlock().expect("locked");
        let password = Password::new(password);
        let opened = wait(&answer(|done| next.login.unlock(target, password, done)));
        let crate::tests::api::UnlockEnd::Unlocked { snapshot, .. } = opened else {
            panic!("still locked: {opened:?}");
        };
        assert_eq!(shapes(&snapshot)[0], "first");
    }
}

/// 모두 비우기를 확인하는 동안 다른 기기가 저장한 것은 지워지지 않는다.
#[test]
fn what_was_saved_after_the_question_is_not_emptied() {
    let rig = rig_for(KeyTask::StartOver);
    let operation = operation(&rig, &rig.snapshot(), KeyTask::StartOver);
    rig.stored(|stored| stored.other_saves(1, &document("theirs")));
    let end = rig.run(operation).end;
    assert!(
        matches!(end, ChangeEnd::Conflict { unsure: false, .. }),
        "{end:?}"
    );
    assert_eq!(rig.stored(|s| s.open(1, None)), Some(document("theirs")));
    assert_eq!(writes(&rig), (1, 0));
}

/// 키 상태를 읽을 수 없으면 키 세대를 칸에서 얻는다.
#[test]
fn an_unreadable_key_state_can_be_started_over() {
    let bad = || json!({ "v": 1, "mode": "other", "key_epoch": 2 });
    let start = |empty: bool| {
        let rig = rig_for(KeyTask::StartOver);
        rig.stored(|stored| {
            stored.key_state = Some(bad());
            if empty {
                stored.set(0, None);
            }
        });
        let operation = rig.snapshot().to_start_over().expect("unreadable");
        (rig, operation)
    };
    for empty in [false, true] {
        let (rig, operation) = start(empty);
        let before = rig.hub.count(READ[0]);
        let (key, _, _) = committed(rig.run(operation).end);
        assert_done(&rig, KeyTask::StartOver, key.as_ref());
        assert_eq!(rig.stored(|stored| stored.epoch()), 3);
        // 읽은 칸이 없을 때만 하나를 읽는다.
        assert_eq!(rig.hub.count(READ[0]) - before, usize::from(empty));
    }

    let (rig, operation) = start(true);
    rig.hub
        .next(READ[0], Next::Refuse(429, None, String::new()));
    let end = rig.run(operation).end;
    let expected = matches!(
        end,
        ChangeEnd::Failed {
            reason: Reason::Busy,
            cleared: false
        }
    );
    assert!(expected, "{end:?}");
    assert_eq!(writes(&rig), (0, 0));
}

/// 로그인이 바뀌었거나 로그아웃한 뒤에는 앞의 확인으로 아무것도 보내지 않는다.
#[test]
fn an_operation_of_another_login_sends_nothing() {
    let rig = rig_for(KeyTask::StartOver);
    let snapshot = rig.snapshot();
    let other = sign_in(&rig.device, &rig.hub, account(2));
    for login in [&other, &rig.login] {
        let operation = operation(&rig, &snapshot, KeyTask::StartOver);
        let end = wait(&answer(|done| login.run(operation, done)));
        assert!(matches!(end.end, ChangeEnd::Dropped), "{end:?}");
        assert!(!end.read_again);
    }
    assert_eq!(writes(&rig), (0, 0));
    let slots: [bool; 3] = SlotId::ALL
        .map(|slot| rig.stored(|s| s.slots[usize::from(slot.get()) - 1].payload.is_some()));
    assert_eq!(slots, [true, false, false]);
}
