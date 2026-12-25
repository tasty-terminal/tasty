//! 어떤 요청의 답에서든 달라진 것을 보았으면 앞의 상태로 만든 쓰기를 보내지 않는다.

use serde_json::json;

use crate::tests::api::{
    ChangeEnd, ClearEnd, FetchEnd, Finished, ForgetAccountEnd, KeyOperation, NewPassword, Password,
    ReadError, RecordWrite, SaveEnd, Snapshot,
};
use crate::tests::hub::{Next, OVERVIEW, TOKEN};
use crate::tests::rig::*;
use crate::tests::stored::{CLEAR, KEYS, PASSWORD, READ, SAVE, Stored, document};

const NEXT: &str = "the next passphrase";
const CLEARED: ClearEnd = ClearEnd::Cleared {
    record: RecordWrite::Written,
};

/// 다른 기기가 바꾼 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Theirs {
    Keys,
    /// 쓰려는 칸.
    Slot,
    /// 다른 칸.
    OtherSlot,
}

const ALL: [Theirs; 3] = [Theirs::Keys, Theirs::Slot, Theirs::OtherSlot];

impl Theirs {
    fn change(self, stored: &mut Stored) {
        match self {
            Self::Keys => stored.other_sets_password("their passphrase"),
            Self::Slot => stored.other_saves(0, &document("theirs")),
            Self::OtherSlot => stored.other_saves(1, &document("theirs")),
        }
    }

    fn before(self) -> Next {
        Next::Before(Box::new(move |stored| self.change(stored)))
    }
}

fn enable(snapshot: &Snapshot) -> KeyOperation {
    let new = NewPassword::check(NEXT, NEXT).expect("a good password");
    snapshot.to_enable(new).expect("a plain account")
}

fn fetch(rig: &Rig, snapshot: &Snapshot) -> FetchEnd {
    wait(&rig.begin_fetch(snapshot, ONE))
}

fn writes(rig: &Rig) -> usize {
    rig.hub.settings_requests("PUT") + rig.hub.settings_requests("DELETE")
}

/// `snapshot`으로 만든 저장, 비우기, 키 변경이 모두 나가지 않는다.
fn assert_stopped(rig: &Rig, snapshot: &Snapshot, name: &str) {
    let sent = writes(rig);
    // 달라진 칸이 아니어도 같다.
    for slot in [ONE, THREE] {
        let end = rig.save(snapshot, slot, "ours");
        assert_eq!(
            (end.end, end.read_again),
            (SaveEnd::NotSent, true),
            "{name}"
        );
    }
    let end = rig.clear(snapshot, ONE);
    assert_eq!(
        (end.end, end.read_again),
        (ClearEnd::NotSent, true),
        "{name}"
    );
    let end: Finished<ChangeEnd> = rig.run(enable(snapshot));
    let conflict = ChangeEnd::Conflict {
        cleared: false,
        unsure: false,
    };
    assert_eq!(format!("{:?}", end.end), format!("{conflict:?}"), "{name}");
    assert!(end.read_again, "{name}");
    assert_eq!(writes(rig), sent, "{name}");
}

/// 새로 읽어 받아들인 상태로는 쓸 수 있다.
fn assert_accepted(rig: &Rig, name: &str) {
    let fresh = rig.snapshot();
    assert_eq!(rig.clear(&fresh, ONE).end, CLEARED, "{name}");
}

/// 앱이 스스로 읽는 것이 실패해 새 상태를 받아들이지 못했어도, 그 전에 온 답이 말한 것은 안다.
#[test]
fn a_read_that_did_not_end_still_tells_what_changed() {
    type First<'a> = &'a dyn Fn(&Rig, &Snapshot);
    let failed_fetch = |rig: &Rig, snapshot: &Snapshot| {
        let end = fetch(rig, snapshot);
        assert!(matches!(end, FetchEnd::Failed(_)), "{end:?}");
    };
    let failed_read = |rig: &Rig, _: &Snapshot| {
        let end = rig.read();
        assert!(matches!(end, Err(ReadError::Request(_))), "{end:?}");
    };
    type Nexts = fn(Theirs) -> Vec<(&'static str, Next)>;
    let cases: [(&str, Nexts, First<'_>); 3] = [
        (
            "the slot of a get",
            |theirs| vec![(READ[0], theirs.before()), (OVERVIEW, Next::Cut)],
            &failed_fetch,
        ),
        (
            "the list after a get",
            |theirs| {
                // 받은 칸은 세대와 크기가 같고 열리지만 않는다. 달라진 것은 목록에서만 보인다.
                let broken = Next::Before(Box::new(|stored| {
                    let bytes = stored.slots[0].payload.as_mut().expect("full");
                    *bytes.last_mut().expect("a byte") ^= 1;
                }));
                let restored = Next::Before(Box::new(move |stored| {
                    let bytes = stored.slots[0].payload.as_mut().expect("full");
                    *bytes.last_mut().expect("a byte") ^= 1;
                    theirs.change(stored);
                }));
                vec![
                    (READ[0], broken),
                    (OVERVIEW, restored),
                    (READ[0], Next::Cut),
                ]
            },
            &failed_fetch,
        ),
        (
            "the list of a read",
            |theirs| vec![(OVERVIEW, theirs.before()), (READ[0], Next::Cut)],
            &failed_read,
        ),
    ];
    for theirs in ALL {
        for (name, nexts, first) in &cases {
            // 칸 하나의 답은 다른 칸을 말하지 않는다.
            if theirs == Theirs::OtherSlot && *name == "the slot of a get" {
                continue;
            }
            let name = format!("{name}, {theirs:?}");
            let rig = Rig::plain();
            let snapshot = rig.snapshot();
            let record = rig.record();
            for (line, next) in nexts(theirs) {
                rig.hub.next(line, next);
            }
            first(&rig, &snapshot);
            assert_stopped(&rig, &snapshot, &name);
            // 되돌림을 판정하지 않았으므로 기억은 그대로다.
            assert_eq!(rig.record(), record, "{name}");
            assert_accepted(&rig, &name);
        }
    }
}

/// 목록과 칸이 두 번 모두 어긋난 읽기. 첫 목록은 앞의 것과 같고 칸의 답에서만 달라진 것이 보인다.
#[test]
fn a_read_that_never_matched_still_tells_what_changed() {
    for theirs in [Theirs::Keys, Theirs::Slot] {
        let rig = Rig::plain();
        let snapshot = rig.snapshot();
        let record = rig.record();
        rig.hub.next(READ[0], theirs.before());
        rig.hub.next(READ[0], theirs.before());
        assert_eq!(rig.read().err(), Some(ReadError::Mismatch));
        assert_stopped(&rig, &snapshot, &format!("{theirs:?}"));
        assert_eq!(rig.record(), record);
        assert_accepted(&rig, &format!("{theirs:?}"));
    }
}

/// 거절된 쓰기의 답, 결과를 모르는 쓰기를 확인하려고 읽은 것, 갱신만 하려고 읽은 목록.
#[test]
fn a_write_that_was_not_made_tells_what_changed() {
    type First<'a> = &'a dyn Fn(&Rig, &Snapshot);
    let save = |rig: &Rig, snapshot: &Snapshot| {
        rig.save(snapshot, ONE, "ours");
    };
    let clear = |rig: &Rig, snapshot: &Snapshot| {
        rig.clear(snapshot, ONE);
    };
    let change = |rig: &Rig, snapshot: &Snapshot| {
        rig.run(enable(snapshot));
    };
    let lost = |line: &'static str, theirs: Theirs| {
        vec![
            (line, Next::Cut),
            (line, Next::Cut),
            (OVERVIEW, theirs.before()),
        ]
    };
    let refused = |line: &'static str, theirs: Theirs| vec![(line, theirs.before())];
    let refreshing = |_: &'static str, theirs: Theirs| {
        vec![
            (TOKEN, Next::LoseAnswer),
            (TOKEN, Next::LoseAnswer),
            (OVERVIEW, theirs.before()),
        ]
    };
    type Nexts<'a> = &'a dyn Fn(&'static str, Theirs) -> Vec<(&'static str, Next)>;
    let cases: [(&str, &'static str, Nexts<'_>, First<'_>); 8] = [
        ("refused save", SAVE[0], &refused, &save),
        ("refused clear", CLEAR[0], &refused, &clear),
        ("refused change", KEYS, &refused, &change),
        ("confirmed clear", CLEAR[0], &lost, &clear),
        ("confirmed change", KEYS, &lost, &change),
        ("refreshing for a save", SAVE[0], &refreshing, &save),
        ("refreshing for a clear", CLEAR[0], &refreshing, &clear),
        ("refreshing for a change", KEYS, &refreshing, &change),
    ];
    for theirs in ALL {
        for (name, line, nexts, first) in cases {
            // Hub는 다른 칸이 바뀐 것으로 칸 하나의 쓰기를 거절하지 않는다.
            if theirs == Theirs::OtherSlot && matches!(name, "refused save" | "refused clear") {
                continue;
            }
            let name = format!("{name}, {theirs:?}");
            let rig = Rig::plain();
            let snapshot = rig.snapshot();
            let record = rig.record();
            if name.starts_with("refreshing") {
                rig.hub.expire_access();
            }
            for (line, next) in nexts(line, theirs) {
                rig.hub.next(line, next);
            }
            first(&rig, &snapshot);
            assert_stopped(&rig, &snapshot, &name);
            assert_eq!(rig.record(), record, "{name}");
        }
    }
}

/// 기록을 지운 뒤 목록만 읽고 칸을 읽지 못했다. 한 칸만 옛것이던 상태로 다른 칸에 쓰지 않는다.
#[test]
fn the_list_read_after_forgetting_tells_what_changed() {
    let rig = Rig::plain();
    rig.stored(|stored| {
        stored.other_saves(1, &document("second"));
        stored.other_saves(1, &document("second"));
    });
    rig.snapshot();
    rig.stored(|stored| stored.slots[1].generation -= 1);
    let snapshot = rig.snapshot();
    let target = snapshot.to_forget().expect("one older slot");
    rig.hub.next(OVERVIEW, Theirs::Keys.before());
    rig.hub.next(READ[0], Next::Cut);
    let end = wait(&answer(|done| rig.login.forget_account(target, done)));
    assert!(
        matches!(end, ForgetAccountEnd::Forgotten { read: Err(_), .. }),
        "{end:?}"
    );
    let end = rig.save(&snapshot, ONE, "ours");
    assert_eq!((end.end, writes(&rig)), (SaveEnd::NotSent, 0));
}

/// 키 세대를 알려고 읽은 칸이 이미 바뀌어 있었다.
#[test]
fn the_slot_read_for_the_key_epoch_tells_what_changed() {
    let rig = Rig::plain();
    rig.stored(|stored| {
        stored.key_state = Some(json!({ "v": 1, "mode": "other", "key_epoch": 2 }));
        stored.set(0, None);
    });
    let operation = rig.snapshot().to_start_over().expect("unreadable");
    rig.hub.next(
        READ[0],
        Next::Before(Box::new(|stored| stored.set(0, Some(b"theirs".to_vec())))),
    );
    let end = rig.run(operation);
    let conflict = matches!(
        end.end,
        ChangeEnd::Conflict {
            cleared: false,
            unsure: false
        }
    );
    assert!(conflict && end.read_again, "{end:?}");
    assert_eq!(writes(&rig), 0);
}

/// 뒤늦게 확인한 변경의 답도 같다. 그 사이에 새로 읽은 상태가 앞의 것이 된다.
#[test]
fn confirming_an_earlier_change_tells_what_changed() {
    for theirs in ALL {
        let rig = Rig::plain();
        let operation = enable(&rig.snapshot());
        for line in [KEYS, KEYS, OVERVIEW] {
            rig.hub.next(line, Next::Cut);
        }
        let ChangeEnd::Unconfirmed(pending) = rig.run(operation).end else {
            panic!("the end is known");
        };
        let snapshot = rig.snapshot();
        rig.hub.next(OVERVIEW, theirs.before());
        wait(&answer(|done| rig.login.confirm(&pending, done)));
        assert_stopped(&rig, &snapshot, &format!("{theirs:?}"));
    }
}

/// 달라졌던 것이 처음 상태로 돌아와도 앞의 상태는 앞의 것이다.
#[test]
fn a_state_that_came_back_is_not_the_one_from_before() {
    let rig = Rig::plain();
    let snapshot = rig.snapshot();
    let before = rig.stored(|stored| stored.clone());
    rig.stored(|stored| Theirs::Keys.change(stored));
    rig.hub.next(READ[0], Next::Cut);
    rig.read().expect_err("a slot is missing");
    rig.stored(|stored| *stored = before);
    rig.hub.next(READ[0], Next::Cut);
    rig.read().expect_err("a slot is missing");
    assert_stopped(&rig, &snapshot, "back");
    assert_accepted(&rig, "back");
}

/// 달라진 것이 없는 답은 앞의 상태를 막지 않는다.
#[test]
fn a_failed_read_without_a_change_stops_nothing() {
    let rig = Rig::plain();
    let snapshot = rig.snapshot();
    rig.hub.next(READ[0], Next::Cut);
    rig.read().expect_err("a slot is missing");
    rig.hub
        .next(CLEAR[0], Next::Refuse(429, None, String::new()));
    let end = rig.clear(&snapshot, ONE).end;
    assert!(matches!(end, ClearEnd::Failed { unsure: false, .. }));
    assert_eq!(rig.clear(&snapshot, ONE).end, CLEARED);
}

/// 자기가 비운 것은 남의 변경이 아니다. 같은 목록에서 다른 칸을 이어서 비울 수 있고, 비운 칸에는 다시 보내지 않는다.
#[test]
fn slots_of_one_list_can_be_cleared_one_after_another() {
    // 답을 받았거나, 답을 잃고 목록에서 알아보았거나, 되풀이한 요청이 거절되어 알아보았다.
    let answered = || vec![];
    let read = || vec![(CLEAR[0], Next::LoseAnswer), (CLEAR[0], Next::Cut)];
    let repeated = || vec![(CLEAR[0], Next::LoseAnswer)];
    let cases: [&dyn Fn() -> Vec<(&'static str, Next)>; 3] = [&answered, &read, &repeated];
    for (case, nexts) in cases.into_iter().enumerate() {
        let rig = Rig::plain();
        rig.stored(|stored| stored.other_saves(1, &document("second")));
        let snapshot = rig.snapshot();
        for (line, next) in nexts() {
            rig.hub.next(line, next);
        }
        assert_eq!(rig.clear(&snapshot, ONE).end, CLEARED, "{case}");
        assert_eq!(rig.clear(&snapshot, TWO).end, CLEARED, "{case}");
        let sent = writes(&rig);
        assert_eq!(rig.clear(&snapshot, ONE).end, ClearEnd::NotSent, "{case}");
        assert_eq!(rig.save(&snapshot, ONE, "ours").end, SaveEnd::NotSent);
        assert_eq!(writes(&rig), sent, "{case}");
    }
}

/// 답을 잃은 쓰기가 되었음을 알게 한 답이 다른 변경도 말한다.
#[test]
fn an_answer_that_found_the_write_done_tells_what_else_changed() {
    let rig = Rig::plain();
    let snapshot = rig.snapshot();
    let saves = |stored: &mut Stored| stored.other_saves(1, &document("theirs"));
    rig.hub.next(CLEAR[0], Next::LoseAfter(Box::new(saves)));
    assert_eq!(rig.clear(&snapshot, ONE).end, CLEARED);
    let sent = writes(&rig);
    assert_eq!(rig.save(&snapshot, THREE, "ours").end, SaveEnd::NotSent);
    assert_eq!(writes(&rig), sent);

    let rig = Rig::plain();
    let snapshot = rig.snapshot();
    let raises = |stored: &mut Stored| {
        stored.key_state = Some(json!({ "v": 1, "mode": "plain", "key_epoch": 2 }));
    };
    rig.hub.next(SAVE[0], Next::LoseAfter(Box::new(raises)));
    rig.hub
        .next(SAVE[0], Next::Refuse(412, None, String::new()));
    rig.save(&snapshot, ONE, "ours");
    let sent = writes(&rig);
    assert_eq!(rig.save(&snapshot, THREE, "ours").end, SaveEnd::NotSent);
    assert_eq!(writes(&rig), sent);
}

/// 앞의 키 상태에 암호를 시험하지 않는다. 틀렸다고 하면 새 암호를 넣은 사용자가 까닭을 모른다.
#[test]
fn a_password_is_not_tried_on_keys_from_before() {
    let rig = Rig::plain();
    rig.stored(|stored| stored.other_sets_password(PASSWORD));
    let snapshot = rig.snapshot();
    rig.stored(|stored| Theirs::Keys.change(stored));
    rig.snapshot();
    let theirs = Password::new("their passphrase");
    let operation = snapshot.to_disable(theirs).expect("encrypted");
    let end = rig.run(operation).end;
    assert!(matches!(end, ChangeEnd::Conflict { .. }), "{end:?}");
}

/// 자기가 저장한 칸도 같다. 키를 바꾼 뒤에는 앞의 상태로 아무것도 보내지 않는다.
#[test]
fn a_state_from_before_an_own_write_is_old_where_it_was_written() {
    let rig = Rig::plain();
    let snapshot = rig.snapshot();
    let saved = SaveEnd::Saved {
        record: RecordWrite::Written,
    };
    assert_eq!(rig.save(&snapshot, ONE, "ours").end, saved);
    assert_eq!(rig.save(&snapshot, ONE, "again").end, SaveEnd::NotSent);
    assert_eq!(rig.save(&snapshot, TWO, "second").end, saved);
    assert_eq!(rig.hub.settings_requests("PUT"), 2);

    let rig = Rig::plain();
    let snapshot = rig.snapshot();
    let end = rig.run(enable(&snapshot)).end;
    assert!(matches!(end, ChangeEnd::Committed { .. }), "{end:?}");
    assert_stopped(&rig, &snapshot, "own change");
    rig.stored(|stored| stored.unlock(NEXT));
}

/// 잠긴 상태도 같다. 암호로 연 것은 같은 상태다.
#[test]
fn a_slot_change_seen_while_locked_outlives_the_password() {
    let rig = Rig::plain();
    rig.stored(|stored| stored.other_sets_password(PASSWORD));
    let locked = rig.snapshot();
    rig.hub.next(OVERVIEW, Theirs::Slot.before());
    rig.hub.next(READ[0], Next::Cut);
    rig.read().expect_err("a slot is missing");
    let opened = crate::tests::snapshot::unlocked(&rig, &locked);
    assert_eq!(rig.save(&opened, ONE, "ours").end, SaveEnd::NotSent);
    assert_eq!(writes(&rig), 0);
}
