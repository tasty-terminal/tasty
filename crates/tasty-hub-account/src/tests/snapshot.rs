//! 저장 칸을 읽고, 옛 상태를 가려내고, 공유 암호로 연다.

use serde_json::json;

use crate::tests::api::{
    Block, ForgetAccountEnd, Item, KeyStateHash, Password, ReadError, Reason, RecordWrite, Sharing,
    SignOutEnd, SlotChange, Snapshot, Storage, UnlockEnd,
};
use crate::tests::hub::{Next, OVERVIEW};
use crate::tests::rig::*;
use crate::tests::sign_in::{WAIT, sign_in};
use crate::tests::stored::{PASSWORD, READ, SAVED_AT, Stored, document};
use crate::tests::support::*;
use tasty_account_envelope::{DataKey, KeyState, Mode};
use tasty_account_hub::{LoginProvider, SlotId};

fn unlock(rig: &Rig, snapshot: &Snapshot, password: &str) -> UnlockEnd {
    let target = snapshot.to_unlock().expect("locked");
    let password = Password::new(password);
    wait(&answer(|done| rig.login.unlock(target, password, done)))
}

pub fn unlocked(rig: &Rig, snapshot: &Snapshot) -> Snapshot {
    match unlock(rig, snapshot, PASSWORD) {
        UnlockEnd::Unlocked { snapshot, .. } => snapshot,
        other => panic!("still locked: {other:?}"),
    }
}

fn forget(rig: &Rig, snapshot: &Snapshot) -> ForgetAccountEnd {
    let target = snapshot.to_forget().expect("it can be forgotten");
    wait(&answer(|done| {
        rig.login.forget_account(target, Vec::new(), done)
    }))
}

fn assert_no_writes(rig: &Rig) {
    assert_eq!(rig.hub.settings_requests("PUT"), 0);
    assert_eq!(rig.hub.settings_requests("DELETE"), 0);
    assert!(rig.hub.settings_requests("GET") > 0);
}

/// 아무 작업도 만들 수 없다.
fn assert_blocked(snapshot: &Snapshot, block: Block) {
    assert_eq!(snapshot.block(), Some(block));
    assert!(snapshot.slots().is_none() && snapshot.sharing().is_none());
    assert!(snapshot.to_unlock().is_none());
    for slot in SlotId::ALL {
        assert!(snapshot.to_save(slot).is_none());
        assert!(snapshot.to_clear(slot).is_none());
        assert!(snapshot.to_fetch(slot).is_none());
    }
}

#[test]
fn an_account_is_read_with_its_slots_and_remembered() {
    let rig = Rig::new();
    let unused = rig.snapshot();
    assert_eq!(unused.sharing(), Some(Sharing::Unused));
    assert_eq!(shapes(&unused), ["Empty"; 3]);
    // 키 상태를 본 적이 없으면 기억할 것도 없다.
    assert_eq!(rig.record(), None);

    rig.stored(|stored| {
        stored.other_saves(0, &document("first"));
        stored.other_saves(2, &document("third"));
    });
    let snapshot = rig.snapshot();
    assert_eq!(snapshot.account_id(), account(1));
    assert_eq!(snapshot.sharing(), Some(Sharing::Plain));
    assert_eq!(snapshot.reported_mode(), Some(Mode::Plain));
    assert_eq!(shapes(&snapshot), ["first", "Empty", "third"]);
    let saved = snapshot.slots().expect("open").each_ref();
    let saved = saved.map(|slot| slot.saved_at.as_deref());
    assert_eq!(saved, [Some(SAVED_AT), None, Some(SAVED_AT)]);
    assert_eq!(rig.generations(), [Some(1), Some(1), Some(2)]);
    // 빈 칸은 읽지 않는다.
    assert_eq!(rig.hub.count(READ[1]), 0);
    assert!(snapshot.to_forget().is_none() && snapshot.to_unlock().is_none());
    assert!(snapshot.to_clear(TWO).is_none() && snapshot.to_fetch(TWO).is_none());
    assert_no_writes(&rig);
}

/// 목록에는 내용이 있는데 칸은 빈 칸이거나 다른 것으로 온다. 한 번 더 읽고 그래도 다르면 읽지 못한 것이다.
#[test]
fn a_slot_that_does_not_match_the_overview_is_read_once_more() {
    let empty = |stored: &Stored| {
        let mut slot = stored.slot(0);
        (slot["payload"], slot["saved_at"]) = (json!(null), json!(null));
        slot
    };
    let other_size = |stored: &Stored| {
        let mut other = stored.clone();
        other.slots[0].payload = Some(b"TSP1\x01short".to_vec());
        other.slot(0)
    };
    let changed = |name: &'static str| {
        move |stored: &Stored| {
            let mut slot = stored.slot(0);
            slot[name] = json!(9);
            slot
        }
    };
    type Broken = Box<dyn Fn(&Stored) -> serde_json::Value>;
    let broken: [Broken; 4] = [
        Box::new(empty),
        Box::new(other_size),
        Box::new(changed("generation")),
        Box::new(changed("key_epoch")),
    ];
    for (at, broken) in broken.iter().enumerate() {
        for times in [1, 2] {
            let rig = Rig::plain();
            let body = rig.stored(|stored| broken(stored)).to_string();
            for _ in 0..times {
                rig.hub.next(READ[0], Next::Refuse(200, None, body.clone()));
            }
            let read = rig.read();
            assert_eq!(rig.hub.count(OVERVIEW), 2, "{at}");
            if times == 1 {
                assert_eq!(
                    shapes(&read.expect("read again")),
                    ["first", "Empty", "Empty"]
                );
            } else {
                assert_eq!(read.expect_err("no match"), ReadError::Mismatch, "{at}");
                assert_eq!(rig.record(), None);
            }
            assert_no_writes(&rig);
        }
    }
}

/// 옛 상태로 돌아간 Hub. 칸을 열지 않고, 기록을 낮추지 않고, 사용자가 확인하면 처음 보는 계정으로 받아들인다.
#[test]
fn an_older_state_is_blocked_until_the_record_is_forgotten() {
    let rig = Rig::plain();
    let old = rig.stored(|stored| stored.clone());
    rig.stored(|stored| stored.other_sets_password(PASSWORD));
    let locked = rig.snapshot();
    assert_eq!(locked.sharing(), Some(Sharing::Locked));
    unlocked(&rig, &locked);
    let remembered = rig.record();
    assert!(rig.device.has(Item::DataKey));

    rig.stored(|stored| *stored = old);
    for _ in 0..2 {
        let stale = rig.snapshot();
        assert_blocked(&stale, Block::Stale);
        assert_eq!(stale.reported_mode(), Some(Mode::Plain));
        assert_eq!(rig.record(), remembered);
    }
    let stale = rig.snapshot();
    rig.device.fail(Op::Delete, Item::DataKey, denied());
    let kept = forget(&rig, &stale);
    assert!(matches!(kept, ForgetAccountEnd::KeyKept(e) if e == denied()));
    assert_eq!(rig.record(), remembered);
    rig.device.heal();
    let ForgetAccountEnd::Forgotten { record, read } = forget(&rig, &stale) else {
        panic!("not forgotten");
    };
    assert_eq!(record, RecordWrite::Written);
    assert_eq!(
        shapes(&read.expect("accepted")),
        ["first", "Empty", "Empty"]
    );
    assert!(!rig.device.has(Item::DataKey));
    assert_eq!(rig.record().map(|record| record.mode), Some(Mode::Plain));
    assert_no_writes(&rig);
}

/// 기록을 지우면 세대가 같은 암호화 계정도 암호를 다시 묻는다.
#[test]
fn forgetting_the_record_asks_for_the_password_again() {
    let rig = Rig::plain();
    rig.stored(|stored| {
        stored.other_sets_password(PASSWORD);
        stored.other_saves(1, &document("second"));
    });
    let snapshot = unlocked(&rig, &rig.snapshot());
    assert_eq!(shapes(&snapshot), ["first", "second", "Empty"]);
    rig.stored(|stored| stored.slots[2].generation -= 1);
    let older = rig.snapshot();
    assert_eq!(shapes(&older), ["first", "second", "Older"]);
    let ForgetAccountEnd::Forgotten { read, .. } = forget(&rig, &older) else {
        panic!("not forgotten");
    };
    let read = read.expect("accepted");
    assert_eq!(read.sharing(), Some(Sharing::Locked));
    assert_eq!(shapes(&read), ["Locked", "Locked", "Empty"]);
}

/// 한 칸만 옛것이면 그 칸만 막는다. 다른 칸의 세대는 기억한다.
#[test]
fn one_older_slot_blocks_only_itself() {
    let rig = Rig::plain();
    rig.stored(|stored| stored.other_saves(1, &document("second")));
    rig.snapshot();
    rig.stored(|stored| {
        stored.slots[0].generation -= 1;
        // 키 상태가 있는 계정에 세대 0은 없다.
        stored.slots[0].generation = stored.slots[0].generation.max(1);
        stored.slots[1].generation = 1;
        stored.other_saves(2, &document("third"));
    });
    let snapshot = rig.snapshot();
    assert_eq!(shapes(&snapshot), ["first", "Older", "third"]);
    assert!(snapshot.to_save(TWO).is_none() && snapshot.to_clear(TWO).is_none());
    assert!(snapshot.to_fetch(TWO).is_none());
    assert!(snapshot.to_save(THREE).is_some() && snapshot.to_forget().is_some());
    assert_eq!(rig.generations(), [Some(1), Some(2), Some(2)]);
}

/// 보인 상태와 새 상태에서 칸 하나가 어떻게 달라졌는지는 막힘, 키, 그 칸의 순서로 본다.
#[test]
fn a_slot_is_compared_by_the_first_row_that_fits() {
    use SlotChange::{Blocked, Changed, Emptied, Keys, Same};
    let saves = |stored: &mut Stored, at| stored.other_saves(at, &document("theirs"));
    type Change<'a> = &'a dyn Fn(&mut Stored);
    let cases: [(&str, Change<'_>, SlotChange); 12] = [
        ("nothing", &|_| {}, Same),
        ("another slot", &|stored| saves(stored, 1), Same),
        ("this slot", &|stored| saves(stored, 0), Changed),
        ("cleared", &|stored| stored.set(0, None), Emptied),
        (
            "cleared and saved",
            &|stored| {
                stored.set(0, None);
                saves(stored, 0);
            },
            Changed,
        ),
        (
            "unreadable",
            &|stored| stored.set(0, Some(b"XXXX".to_vec())),
            Changed,
        ),
        (
            "a passphrase",
            &|stored| stored.other_sets_password(PASSWORD),
            Keys,
        ),
        (
            "a passphrase and an empty slot",
            &|stored| {
                stored.other_sets_password(PASSWORD);
                stored.set(0, None);
            },
            Keys,
        ),
        (
            "on and off again",
            &|stored| {
                stored.other_sets_password(PASSWORD);
                stored.other_turns_password_off();
            },
            Keys,
        ),
        (
            "this slot is older",
            &|stored| stored.slots[0].generation -= 1,
            Blocked,
        ),
        (
            "another slot is older",
            &|stored| stored.slots[1].generation -= 1,
            Same,
        ),
        (
            "no key state",
            &|stored| *stored = Stored::new(account(1)),
            Blocked,
        ),
    ];
    for (name, change, expected) in cases {
        let rig = Rig::plain();
        rig.stored(|stored| {
            saves(stored, 0);
            saves(stored, 1);
        });
        let shown = rig.snapshot();
        rig.stored(change);
        let now = rig.snapshot();
        assert_eq!(shown.mark().change_to(&now, ONE), Some(expected), "{name}");
    }
    // 키 세대가 달라도 막힌 것이 먼저다.
    let rig = Rig::plain();
    let old = rig.stored(|stored| stored.clone());
    rig.stored(|stored| stored.other_sets_password(PASSWORD));
    let shown = rig.snapshot();
    rig.stored(|stored| *stored = old);
    assert_eq!(shown.mark().change_to(&rig.snapshot(), ONE), Some(Blocked));
    // 첫 저장은 키 상태도 만든다.
    let rig = Rig::new();
    let unused = rig.snapshot();
    rig.stored(|stored| saves(stored, 0));
    assert_eq!(unused.mark().change_to(&rig.snapshot(), ONE), Some(Keys));
}

/// 비우기가 만들 세대 그대로 비어 있을 때만 그 비우기가 된 것으로 본다. 키 세대는 보지 않는다.
#[test]
fn a_clear_is_known_to_have_worked_by_the_next_generation() {
    fn saves(stored: &mut Stored, at: usize) {
        stored.other_saves(at, &document("theirs"));
    }
    type Case = (&'static str, fn(&mut Stored), bool);
    let cases: [Case; 6] = [
        ("nothing", |_| {}, false),
        ("cleared", |stored| stored.set(0, None), true),
        ("saved", |stored| saves(stored, 0), false),
        (
            "saved and cleared",
            |stored| {
                saves(stored, 0);
                stored.set(0, None);
            },
            false,
        ),
        ("another slot", |stored| stored.set(1, None), false),
        ("older", |stored| stored.slots[0].generation -= 1, false),
    ];
    for (name, change, expected) in cases {
        let rig = Rig::plain();
        rig.stored(|stored| {
            saves(stored, 0);
            saves(stored, 1);
        });
        let shown = rig.snapshot().mark();
        rig.stored(change);
        assert_eq!(
            shown.is_cleared_in(&rig.snapshot(), ONE),
            expected,
            "{name}"
        );
    }
}

#[test]
fn each_unusable_key_state_is_told_apart() {
    let bad = json!({ "v": 1, "mode": "other", "key_epoch": 1 });
    let newer = json!({ "v": 2, "mode": "plain", "key_epoch": 1 });
    for (state, block, forgets) in [
        (json!(null), Block::KeyStateMissing, true),
        (newer, Block::KeyStateNewer, false),
        (bad, Block::KeyStateBad, false),
    ] {
        let rig = Rig::plain();
        rig.snapshot();
        rig.stored(|stored| {
            if state.is_null() {
                *stored = Stored::new(account(1));
            } else {
                stored.key_state = Some(state);
            }
        });
        let snapshot = rig.snapshot();
        assert_blocked(&snapshot, block);
        assert_eq!(snapshot.to_forget().is_some(), forgets, "{block:?}");
        assert_eq!(rig.generations(), [Some(1); 3]);
    }

    // 암호화된 계정이 같은 키 세대에서 평문이 됐다.
    let rig = Rig::plain();
    rig.stored(|stored| stored.other_sets_password(PASSWORD));
    rig.snapshot();
    rig.stored(|stored| {
        stored.key_state = Some(json!({ "v": 1, "mode": "plain", "key_epoch": 2 }));
    });
    let snapshot = rig.snapshot();
    assert_blocked(&snapshot, Block::Refused);
    assert!(snapshot.to_forget().is_none());
    assert_eq!(rig.record().map(|r| r.mode), Some(Mode::Encrypted));
}

/// 칸의 모양. 봉투의 판과 형식은 키가 없어도 본다.
#[test]
fn a_slot_is_shaped_by_the_first_row_that_fits() {
    let newer_document = b"[tasty_export]\nformat = \"tasty-settings\"\nversion = 99\n";
    let raw = |bytes: &[u8]| {
        let bytes = bytes.to_vec();
        move |stored: &mut Stored| stored.set(1, Some(bytes))
    };
    let sealed = |bytes: &[u8]| {
        let bytes = bytes.to_vec();
        move |stored: &mut Stored| stored.other_saves(1, &bytes)
    };
    type Put = Box<dyn Fn() -> Box<dyn FnOnce(&mut Stored)>>;
    let put = |bytes: &'static [u8], seal: bool| -> Put {
        Box::new(move || {
            if seal {
                Box::new(sealed(bytes))
            } else {
                Box::new(raw(bytes))
            }
        })
    };
    let zeros: &[u8] = &[0; 60];
    let encrypted_v1: &[u8] = Vec::leak([b"TSE1\x01", zeros].concat());
    for (bytes, seal, plain, encrypted, locked) in [
        (&b"TSP1\x02x"[..], false, "Newer", "Newer", "Newer"),
        (b"TSE1\x02x", false, "Newer", "Newer", "Newer"),
        (b"TSP1\x01x", false, "Damaged", "Damaged", "Damaged"),
        (encrypted_v1, false, "Damaged", "Damaged", "Locked"),
        (b"XXXX\x01x", false, "Damaged", "Damaged", "Damaged"),
        (b"TSE1\x01x", false, "Damaged", "Damaged", "Damaged"),
        (newer_document, true, "Newer", "Newer", "Locked"),
        (b"not a document", true, "Damaged", "Damaged", "Locked"),
    ] {
        let put = put(bytes, seal);
        let rig = Rig::plain();
        rig.stored(put());
        assert_eq!(shapes(&rig.snapshot()), ["first", plain, "Empty"]);

        let rig = Rig::plain();
        rig.stored(|stored| stored.other_sets_password(PASSWORD));
        rig.stored(put());
        let snapshot = rig.snapshot();
        assert_eq!(shapes(&snapshot), ["Locked", locked, "Empty"], "{bytes:?}");
        let snapshot = unlocked(&rig, &snapshot);
        assert_eq!(
            shapes(&snapshot),
            ["first", encrypted, "Empty"],
            "{bytes:?}"
        );
    }
}

/// 키가 없을 때 형식을 보려고 쓰는 0으로 된 키로 서버가 잠근 칸. 열린 것으로 보이면 안 된다.
#[test]
fn a_slot_sealed_with_a_known_key_does_not_open_a_locked_account() {
    let rig = Rig::plain();
    rig.stored(|stored| {
        stored.other_sets_password(PASSWORD);
        stored.data_key = Some(DataKey::from_bytes(&[0; 32]));
        stored.other_saves(1, &document("forged"));
    });
    assert_eq!(shapes(&rig.snapshot()), ["Locked", "Locked", "Empty"]);
}

/// 암호로 열 때는 Hub에 요청하지 않는다. 키는 이 컴퓨터에 남아 다시 켜도 열린다.
#[test]
fn the_password_opens_the_slots_without_a_request() {
    let mut rig = Rig::plain();
    rig.stored(|stored| stored.other_sets_password(PASSWORD));
    let locked = rig.snapshot();
    assert_eq!(locked.sharing(), Some(Sharing::Locked));
    assert!(!locked.has_other_key(), "there was no key");
    assert!(
        locked.to_save(ONE).is_none(),
        "a locked account takes no save"
    );
    assert!(locked.to_clear(ONE).is_some());
    let requests = rig.hub.state().requests.len();
    let wrong = unlock(&rig, &locked, "another passphrase");
    assert!(matches!(wrong, UnlockEnd::Wrong), "{wrong:?}");
    assert!(!rig.device.has(Item::DataKey));
    let UnlockEnd::Unlocked { snapshot, storage } = unlock(&rig, &locked, PASSWORD) else {
        panic!("still locked");
    };
    assert_eq!(storage, Storage::System);
    assert_eq!(snapshot.sharing(), Some(Sharing::Encrypted));
    assert_eq!(shapes(&snapshot), ["first", "Empty", "Empty"]);
    assert_eq!(rig.hub.state().requests.len(), requests);

    rig.restart();
    assert_eq!(rig.snapshot().sharing(), Some(Sharing::Encrypted));
    // 다른 기기가 암호를 바꾸면 그 키를 쓰지 않는다.
    rig.stored(|stored| stored.other_sets_password("the next passphrase"));
    let replaced = rig.snapshot();
    assert_eq!(replaced.sharing(), Some(Sharing::Locked));
    assert!(replaced.has_other_key());
    let UnlockEnd::Unlocked { snapshot, .. } = unlock(&rig, &replaced, "the next passphrase")
    else {
        panic!("still locked");
    };
    assert!(!snapshot.has_other_key());
    // 키 저장소가 거부하면 키가 없는 것으로 다루지 않는다.
    rig.stored(|stored| stored.other_sets_password(PASSWORD));
    unlocked(&rig, &rig.snapshot());
    rig.device.restart();
    rig.device.fail(Op::Get, Item::DataKey, unavailable());
    rig.login = crate::tests::sign_in::opened_login(&rig.device);
    rig.device.heal();
    rig.device.fail(Op::Get, Item::DataKey, denied());
    assert_eq!(
        rig.read().expect_err("denied"),
        ReadError::KeyStore(denied())
    );
}

/// 암호가 꺼졌는데 지우지 못한 키. 쓰지 않고, 읽을 때마다 다시 지운다.
#[test]
fn a_key_without_use_is_deleted_whenever_the_account_is_read() {
    let mut rig = Rig::plain();
    rig.stored(|stored| stored.other_sets_password(PASSWORD));
    unlocked(&rig, &rig.snapshot());
    rig.stored(Stored::other_turns_password_off);
    rig.device.fail(Op::Delete, Item::DataKey, unavailable());
    let plain = rig.snapshot();
    assert_eq!(plain.sharing(), Some(Sharing::Plain));
    assert_eq!(rig.record().map(|r| r.mode), Some(Mode::Plain));
    assert!(rig.device.has(Item::DataKey));
    rig.save(&plain, TWO, "second");
    let sent = rig.stored(|stored| stored.slots[1].payload.clone());
    assert!(sent.expect("saved").starts_with(b"TSP1"));
    assert_eq!(rig.generations(), [Some(3), Some(4), Some(3)]);

    rig.device.heal();
    rig.restart();
    assert!(rig.device.has(Item::DataKey));
    rig.device.store.state().calls.clear();
    // 지운 뒤에 기록을 쓴다.
    let before = rig.record();
    rig.stored(|stored| stored.other_saves(2, &document("third")));
    let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
    let (path, at_delete) = (rig.device.record(), seen.clone());
    rig.device.before(Op::Delete, Item::DataKey, move || {
        *at_delete.lock().expect("a value") = std::fs::read_to_string(path).ok();
    });
    rig.snapshot();
    assert!(!rig.device.has(Item::DataKey));
    assert_ne!(rig.record(), before);
    let at_delete = seen.lock().expect("a value").take().expect("deleted");
    let now = std::fs::read_to_string(rig.device.record()).expect("the record");
    assert_ne!(at_delete, now, "the record is raised after the deletion");
}

/// 토큰을 지우지 못한 로그아웃 뒤에 늦은 읽기가 끝나도 잠긴 채로 있다.
#[test]
fn a_late_read_does_not_unlock_after_a_sign_out_that_failed() {
    let rig = Rig::plain();
    rig.stored(|stored| stored.other_sets_password(PASSWORD));
    let open = unlocked(&rig, &rig.snapshot());
    let (held, release) = rig.hub.hold(OVERVIEW);
    let late = rig.begin_read();
    held.recv_timeout(WAIT).expect("the request");
    rig.device.fail(Op::Delete, Item::Login, denied());
    let done = answer(|done| {
        rig.device
            .account
            .sign_out(&rig.login, done)
            .expect("a thread");
    });
    assert!(matches!(wait(&done), SignOutEnd::LoginKept { .. }));
    release.send(()).expect("the hub waits");
    assert_eq!(wait(&late).expect_err("late"), ReadError::Dropped);
    // 그 전에 연 상태로는 아무것도 하지 않는다.
    let end = rig.save(&open, ONE, "late");
    assert_eq!(end.end, crate::SaveEnd::Dropped);
    assert!(!end.read_again);
    assert_eq!(rig.hub.settings_requests("PUT"), 0);
    let locked = rig.snapshot();
    assert_eq!(locked.sharing(), Some(Sharing::Locked));
    assert!(!rig.device.has(Item::DataKey));
}

/// 다른 로그인에서 읽은 상태와, 바뀐 로그인으로는 요청하지 않는다.
#[test]
fn a_snapshot_of_another_login_sends_nothing() {
    let rig = Rig::plain();
    let of_a = rig.snapshot();
    let b = sign_in(&rig.device, &rig.hub, account(2));
    let before = rig.hub.settings_requests("");
    for login in [&b, &rig.login] {
        let save = of_a.to_save(ONE).expect("open");
        let save = answer(|done| login.save(save, document("other"), done));
        assert_eq!(wait(&save).end, crate::SaveEnd::Dropped);
        let clear = of_a.to_clear(ONE).expect("full");
        let clear = answer(|done| login.clear(clear, done));
        assert_eq!(wait(&clear).end, crate::ClearEnd::Dropped);
    }
    assert_eq!(rig.hub.settings_requests(""), before);
    let read = wait(&answer(|done| b.read(Vec::new(), done))).expect("the new login");
    assert_eq!(read.account_id(), account(2));
}

/// 읽지 못한 까닭과 화면에 보일 이유. 앞의 이름은 그대로 둔다.
#[test]
fn a_failed_read_says_why_and_keeps_the_name() {
    let rig = Rig::plain();
    assert_eq!(rig.login.profile(), None);
    for (status, wait, reason) in [(429, Some(9), Reason::Busy), (403, None, Reason::Server)] {
        rig.hub
            .next(OVERVIEW, Next::Refuse(status, wait, String::new()));
        assert_eq!(rig.read().expect_err("refused").reason(), reason);
        assert_eq!(rig.login.profile(), None);
    }
    rig.stored(|stored| stored.name = json!("x".repeat(80)));
    rig.snapshot();
    let profile = rig.login.profile().expect("a profile");
    assert_eq!(profile.display_name.map(|name| name.len()), Some(64));
    assert_eq!(profile.login_provider, LoginProvider::Github);
    // 되돌림으로 막혀도 이름은 바꾼다.
    rig.stored(|stored| {
        *stored = Stored::new(account(1));
        (stored.name, stored.provider) = (json!("  "), "other".to_owned());
    });
    assert_eq!(rig.snapshot().block(), Some(Block::KeyStateMissing));
    let profile = rig.login.profile().expect("a profile");
    assert_eq!(profile.display_name, None);
    assert_eq!(profile.login_provider, LoginProvider::Other);
    rig.hub.next(OVERVIEW, Next::Stop);
    let failed = rig.read().expect_err("lost");
    assert_eq!(failed.reason(), Reason::Server);
    assert_eq!(
        rig.read().expect_err("closed").reason(),
        Reason::Unreachable
    );
    assert_eq!(rig.login.profile(), Some(profile));
}

/// 키는 키 상태 전체의 해시가 맞아야 쓴다. 같은 키 세대라도 다른 키 상태면 잠긴다.
#[test]
fn a_key_of_another_key_state_in_the_same_epoch_is_not_used() {
    let rig = Rig::plain();
    let before = rig.stored(|stored| stored.clone());
    rig.stored(|stored| stored.other_sets_password(PASSWORD));
    unlocked(&rig, &rig.snapshot());
    let state = |stored: &mut Stored| {
        let text = stored.key_state.as_ref().expect("a state").to_string();
        KeyStateHash::of(&KeyState::from_json(&text).expect("a state"))
    };
    let first = rig.stored(state);
    rig.stored(|stored| {
        *stored = before;
        stored.other_sets_password(PASSWORD);
    });
    assert_ne!(rig.stored(state), first);
    let locked = rig.snapshot();
    assert_eq!(locked.sharing(), Some(Sharing::Locked));
    assert_eq!(shapes(&locked), ["Locked", "Empty", "Empty"]);
}

/// 상태를 버린 뒤에도 비교할 수 있고, 다른 계정의 상태와는 비교하지 않는다.
#[test]
fn a_state_can_be_compared_after_it_is_dropped_but_not_with_another_account() {
    let rig = Rig::plain();
    let shown = rig.snapshot();
    let mark = shown.mark();
    drop(shown);
    assert_eq!(mark.change_to(&rig.snapshot(), ONE), Some(SlotChange::Same));
    // 같은 Hub의 다른 계정이다.
    let login = sign_in(&rig.device, &rig.hub, account(7));
    let other = wait(&answer(|done| login.read(Vec::new(), done))).expect("the other account");
    assert_eq!(mark.change_to(&other, ONE), None);
}
