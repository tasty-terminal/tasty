//! 저장, 비우기, 받기.

use std::sync::mpsc::Receiver;

use serde_json::Value;

use crate::tests::api::{
    ClearEnd, FetchEnd, Item, ReadError, Reason, RecordWrite, SaveEnd, SignOutEnd, Snapshot,
};
use crate::tests::hub::{Next, OVERVIEW, Request, TOKEN};
use crate::tests::rig::*;
use crate::tests::sign_in::WAIT;
use crate::tests::snapshot::unlocked;
use crate::tests::stored::{CLEAR, KEYS, PASSWORD, READ, SAVE, Stored, document};
use crate::tests::support::*;

const SAVED: SaveEnd = SaveEnd::Saved {
    record: RecordWrite::Written,
};
const KEYS_CHANGED: SaveEnd = SaveEnd::KeysChanged { login_ended: false };
const CLEARED: ClearEnd = ClearEnd::Cleared {
    record: RecordWrite::Written,
};

fn other(name: &'static str) -> Next {
    Next::Before(Box::new(move |stored| {
        stored.other_saves(0, &document(name));
    }))
}

fn sent(rig: &Rig, line: &str) -> Vec<Request> {
    let state = rig.hub.state();
    let sent = state.requests.iter().filter(|r| r.line == line);
    sent.cloned().collect()
}

fn id(request: &Request) -> Value {
    let body: Value = serde_json::from_str(&request.body).expect("json");
    body["request_id"].clone()
}

/// 로그인이 만료된 답: 접근 토큰이 거절되고 갱신도 거절된다.
fn expire_at(rig: &Rig, line: &'static str) {
    rig.hub.next(line, Next::Refuse(401, None, String::new()));
    let invalid = r#"{"error":"invalid_grant"}"#.to_owned();
    rig.hub.next(TOKEN, Next::Refuse(400, None, invalid));
}

fn encrypted() -> (Rig, Snapshot) {
    let rig = Rig::plain();
    rig.stored(|stored| stored.other_sets_password(PASSWORD));
    let snapshot = unlocked(&rig, &rig.snapshot());
    (rig, snapshot)
}

#[test]
fn a_save_is_sealed_for_the_account_that_was_read() {
    let rig = Rig::plain();
    let end = rig.save(&rig.snapshot(), TWO, "second");
    assert_eq!((end.end, end.read_again), (SAVED, true));
    assert_eq!(rig.generations(), [Some(1), Some(2), Some(1)]);
    assert_eq!(rig.stored(|s| s.open(1, None)), Some(document("second")));

    let (rig, snapshot) = encrypted();
    assert_eq!(rig.save(&snapshot, ONE, "secret name").end, SAVED);
    let bytes = rig.stored(|stored| stored.slots[0].payload.clone());
    assert!(bytes.expect("saved").starts_with(b"TSE1"));
    assert_eq!(
        rig.stored(|s| s.open(0, None)),
        Some(document("secret name"))
    );
    assert_eq!(rig.generations(), [Some(3), Some(2), Some(2)]);
    assert_eq!(shapes(&rig.snapshot()), ["secret name", "Empty", "Empty"]);
}

#[test]
fn a_document_that_is_too_large_is_not_sent() {
    for rig in [Rig::new(), Rig::plain()] {
        let target = rig.snapshot().to_save(ONE).expect("open");
        let bytes = vec![b'#'; 4 * 1024 * 1024 + 1];
        let end = wait(&answer(|done| rig.login.save(target, bytes, done)));
        assert_eq!(end.end, SaveEnd::TooLarge);
        assert_eq!(rig.hub.settings_requests("PUT"), 0);
    }
}

/// 다른 기기가 먼저 바꿨다. 옛 조건의 요청 하나가 거절되고 더 보내지 않는다.
#[test]
fn a_save_over_a_change_of_another_device_is_refused_once() {
    let changed: [(Next, SaveEnd); 4] = [
        (other("theirs"), SaveEnd::Conflict),
        (
            Next::Before(Box::new(|stored| stored.set(0, None))),
            SaveEnd::Emptied,
        ),
        (
            Next::Before(Box::new(|stored| stored.other_sets_password(PASSWORD))),
            KEYS_CHANGED,
        ),
        (
            // 이 기기가 본 것보다 옛 상태가 됐다.
            Next::Before(Box::new(|stored| *stored = Stored::new(account(1)))),
            SaveEnd::Blocked,
        ),
    ];
    for (next, expected) in changed {
        let rig = Rig::plain();
        let snapshot = rig.snapshot();
        rig.hub.next(SAVE[0], next);
        let end = rig.save(&snapshot, ONE, "ours");
        assert_eq!((end.end, end.read_again), (expected.clone(), true));
        assert_eq!(rig.hub.settings_requests("PUT"), 1);
        let now = rig.stored(|stored| stored.slots[0].payload.clone());
        assert_ne!(
            now,
            Some([b"TSP1\x01", document("ours").as_slice()].concat())
        );
        // 받은 요청은 사용자가 본 세대의 것이다.
        let request = &sent(&rig, SAVE[0])[0];
        assert_eq!(request.generation(), 1);
        assert_eq!(rig.generations(), [Some(1); 3], "{expected:?}");
    }
}

/// 다른 기기가 암호를 바꾼 것을 읽은 뒤에는 옛 키로 저장할 수 없다.
#[test]
fn a_key_of_older_keys_seals_nothing() {
    let (rig, snapshot) = encrypted();
    assert_eq!(rig.save(&snapshot, ONE, "before").end, SAVED);
    rig.stored(|stored| stored.other_sets_password("the next passphrase"));
    let locked = rig.snapshot();
    assert!(locked.to_save(ONE).is_none());
    assert_eq!(rig.hub.settings_requests("PUT"), 1);
}

/// 응답을 잃으면 같은 요청을 한 번 다시 보내고, 그래도 모르면 모른다고 한다. 새 요청을 만들지 않는다.
#[test]
fn a_save_without_an_answer_is_repeated_as_the_same_request() {
    let rig = Rig::plain();
    rig.hub.next(SAVE[0], Next::LoseAnswer);
    assert_eq!(rig.save(&rig.snapshot(), ONE, "ours").end, SAVED);
    let [first, second] = &sent(&rig, SAVE[0])[..] else {
        panic!("two sendings");
    };
    assert_eq!(id(first), id(second));
    assert_eq!(
        (&first.if_match, &first.body),
        (&second.if_match, &second.body)
    );

    let rig = Rig::plain();
    let snapshot = rig.snapshot();
    rig.hub.next(SAVE[0], Next::Cut);
    rig.hub
        .next(SAVE[0], Next::Refuse(429, None, String::new()));
    let reads = rig.hub.settings_requests("GET");
    let end = rig.save(&snapshot, ONE, "ours");
    let unsure = |reason, login_ended| SaveEnd::Unsure {
        reason,
        login_ended,
    };
    assert_eq!(
        (end.end, end.read_again),
        (unsure(Reason::Busy, false), true)
    );
    assert_eq!(rig.hub.settings_requests("PUT"), 2);
    assert_eq!(rig.hub.settings_requests("GET"), reads);

    // 다시 보내다가 만료됐다. 저장했는지는 모른다.
    let snapshot = rig.snapshot();
    rig.hub.next(SAVE[0], Next::LoseAnswer);
    expire_at(&rig, SAVE[0]);
    let end = rig.save(&snapshot, ONE, "ours");
    assert_eq!(
        (end.end, end.read_again),
        (unsure(Reason::Server, true), false)
    );

    // 처음부터 만료됐거나 거절됐으면 바뀐 것이 없다.
    let rig = Rig::plain();
    let snapshot = rig.snapshot();
    rig.hub
        .next(SAVE[0], Next::Refuse(429, Some(30), String::new()));
    let end = rig.save(&snapshot, ONE, "ours");
    assert_eq!(
        (end.end, end.read_again),
        (SaveEnd::NotSaved(Reason::Busy), false)
    );
    expire_at(&rig, SAVE[0]);
    let end = rig.save(&snapshot, ONE, "ours");
    assert_eq!((end.end, end.read_again), (SaveEnd::LoginEnded, false));
}

/// 바뀐 것이 없음이 확실하면 앞의 상태를 그대로 쓴다. 그 밖에는 다시 읽는다.
#[test]
fn a_certain_failure_does_not_read_the_slots_again() {
    let refuse = |status| Next::Refuse(status, None, String::new());
    for (nexts, again) in [
        (vec![refuse(429)], false),
        (vec![refuse(403)], false),
        // 같은 요청 번호가 이미 쓰였다는 거절도 409다.
        (
            vec![Next::Refuse(
                409,
                None,
                r#"{"code":"request_id_reused"}"#.to_owned(),
            )],
            true,
        ),
        (vec![refuse(412)], true),
        (vec![Next::Cut, refuse(429)], true),
    ] {
        let rig = Rig::plain();
        let snapshot = rig.snapshot();
        let count = nexts.len();
        for next in nexts {
            rig.hub.next(SAVE[0], next);
        }
        let end = rig.save(&snapshot, ONE, "ours");
        assert_eq!(end.read_again, again, "{end:?}");
        assert_eq!(rig.hub.settings_requests("PUT"), count);
    }

    for (next, again) in [
        (refuse(429), false),
        (refuse(403), false),
        (refuse(412), true),
    ] {
        let rig = Rig::plain();
        rig.hub.next(CLEAR[0], next);
        let end = rig.clear(&rig.snapshot(), ONE);
        assert!(matches!(end.end, ClearEnd::Failed { .. }), "{end:?}");
        assert_eq!(end.read_again, again, "{end:?}");
    }

    // 다시 만든 첫 저장이 429면 처음부터 확실한 것이 아니다. 앞의 거절이 상태가 옛것임을 알렸다.
    for rebuilt in [false, true] {
        let rig = Rig::new();
        let snapshot = rig.snapshot();
        if rebuilt {
            rig.hub.next(KEYS, refuse(409));
        }
        rig.hub.next(KEYS, refuse(429));
        let end = rig.save(&snapshot, ONE, "ours");
        assert_eq!(
            (end.end, end.read_again),
            (SaveEnd::NotSaved(Reason::Busy), rebuilt)
        );
    }

    let rig = Rig::plain();
    let snapshot = rig.snapshot();
    rig.hub.next(SAVE[0], Next::Stop);
    // 첫 연결은 끊겨 응답을 잃은 것이고, 그 뒤로는 연결되지 않는다.
    let end = rig.save(&snapshot, ONE, "ours");
    assert!(matches!(end.end, SaveEnd::Unsure { .. }) && end.read_again);
    let end = rig.save(&snapshot, ONE, "ours");
    assert_eq!(
        (end.end, end.read_again),
        (SaveEnd::NotSaved(Reason::Unreachable), false)
    );
}

/// 토큰의 갱신이 답을 잃었으면 읽기로 한 번 더 갱신한다. 저장은 다시 보내지 않는다.
#[test]
fn a_refresh_lost_during_a_save_is_made_again_without_the_save() {
    for ends in [false, true] {
        let rig = Rig::plain();
        let snapshot = rig.snapshot();
        rig.hub.expire_access();
        rig.hub.next(TOKEN, Next::LoseAnswer);
        rig.hub.next(TOKEN, Next::LoseAnswer);
        if ends {
            let invalid = r#"{"error":"invalid_grant"}"#.to_owned();
            rig.hub.next(TOKEN, Next::Refuse(400, None, invalid));
        }
        let before = (rig.hub.count(TOKEN), rig.hub.count(OVERVIEW));
        let end = rig.save(&snapshot, ONE, "ours");
        let expected = match ends {
            true => SaveEnd::LoginEnded,
            false => SaveEnd::NotSaved(Reason::Server),
        };
        assert_eq!((end.end, end.read_again), (expected, false));
        assert_eq!(rig.hub.count(TOKEN) - before.0, 3);
        assert_eq!(rig.hub.count(OVERVIEW) - before.1, usize::from(!ends));
        // 만료된 토큰으로 보낸 하나는 거절됐다.
        assert_eq!(rig.hub.settings_requests("PUT"), 1);
    }
}

/// 갱신만 하려고 읽은 목록에서 다른 기기의 변경이 보이면 다시 읽게 한다. 키 상태가 달라졌으면 앱이 다시 읽기 전에 같은
/// 상태로 또 불러도 옛 모드나 옛 키로 만든 것을 보내지 않는다.
#[test]
fn a_change_seen_while_refreshing_makes_the_state_old() {
    let lose_refresh = |rig: &Rig| {
        rig.hub.expire_access();
        rig.hub.next(TOKEN, Next::LoseAnswer);
        rig.hub.next(TOKEN, Next::LoseAnswer);
    };
    let writes = |rig: &Rig| ["PUT", "DELETE"].map(|method| rig.hub.settings_requests(method));
    let unused = || {
        let rig = Rig::new();
        let snapshot = rig.snapshot();
        (rig, snapshot)
    };
    let plain = || {
        let rig = Rig::plain();
        let snapshot = rig.snapshot();
        (rig, snapshot)
    };
    let not_saved = SaveEnd::NotSaved(Reason::Server);
    // 다른 기기가 암호를 켰거나 바꿨다.
    for start in [&unused as &dyn Fn() -> (Rig, Snapshot), &plain, &encrypted] {
        let (rig, snapshot) = start();
        let record = rig.record();
        rig.stored(|stored| stored.other_sets_password("their passphrase"));
        lose_refresh(&rig);
        let end = rig.save(&snapshot, ONE, "ours");
        assert_eq!((end.end, end.read_again), (not_saved.clone(), true));
        // 되돌림을 판정하지 않았으므로 기록은 그대로다.
        assert_eq!(rig.record(), record);
        // 만료된 토큰으로 보낸 하나뿐이다.
        assert_eq!(writes(&rig), [1, 0]);
        let end = rig.save(&snapshot, ONE, "ours");
        assert_eq!((end.end, end.read_again), (SaveEnd::NotSent, true));
        if snapshot.to_clear(ONE).is_some() {
            let end = rig.clear(&snapshot, ONE);
            assert_eq!((end.end, end.read_again), (ClearEnd::NotSent, true));
        }
        assert_eq!(writes(&rig), [1, 0]);
    }

    // 비우다가 본 것도 같다.
    let (rig, snapshot) = plain();
    rig.stored(|stored| stored.other_sets_password(PASSWORD));
    lose_refresh(&rig);
    assert!(rig.clear(&snapshot, ONE).read_again);
    assert_eq!(rig.save(&snapshot, ONE, "ours").end, SaveEnd::NotSent);
    assert_eq!(writes(&rig), [0, 1]);

    // 칸만 달라졌어도 다시 읽게 하고, 그 전에 또 부른 것은 보내지 않는다.
    let (rig, snapshot) = plain();
    rig.stored(|stored| stored.other_saves(0, &document("theirs")));
    lose_refresh(&rig);
    let end = rig.save(&snapshot, ONE, "ours");
    assert_eq!((end.end, end.read_again), (not_saved, true));
    assert_eq!(rig.save(&snapshot, ONE, "ours").end, SaveEnd::NotSent);
    assert_eq!(rig.stored(|s| s.open(0, None)), Some(document("theirs")));
}

/// 거절된 답에 담긴 상태와, 결과를 모르는 쓰기를 확인하려고 읽은 목록에서 다른 기기가 암호를 켠 것을 보았다. 앱이 다시
/// 읽기 전에 같은 상태로 또 저장해도 평문 문서를 보내지 않는다.
#[test]
fn keys_seen_in_any_answer_stop_the_next_save() {
    let theirs = || -> Next {
        Next::Before(Box::new(|stored| {
            stored.other_sets_password("their passphrase");
        }))
    };
    let lost =
        |line: &'static str| vec![(line, Next::Cut), (line, Next::Cut), (OVERVIEW, theirs())];
    let clear = |rig: &Rig, snapshot: &Snapshot| {
        let end = rig.clear(snapshot, ONE).end;
        assert!(
            matches!(end, ClearEnd::Conflict | ClearEnd::ConflictUnsure),
            "{end:?}"
        );
    };
    let save = |rig: &Rig, snapshot: &Snapshot| {
        assert_eq!(rig.save(snapshot, ONE, "ours").end, KEYS_CHANGED);
    };
    type First<'a> = &'a dyn Fn(&Rig, &Snapshot);
    type Case<'a> = (&'a str, Rig, Vec<(&'static str, Next)>, First<'a>);
    let cases: [Case<'_>; 6] = [
        (
            "refused clear",
            Rig::plain(),
            vec![(CLEAR[0], theirs())],
            &clear,
        ),
        ("confirmed clear", Rig::plain(), lost(CLEAR[0]), &clear),
        (
            "refused save",
            Rig::plain(),
            vec![(SAVE[0], theirs())],
            &save,
        ),
        (
            "save refused after a lost answer",
            Rig::plain(),
            vec![
                (
                    SAVE[0],
                    Next::LoseAfter(Box::new(|stored| stored.other_sets_password(PASSWORD))),
                ),
                (SAVE[0], Next::Refuse(412, None, String::new())),
            ],
            &save,
        ),
        (
            "refused first save",
            Rig::new(),
            vec![(KEYS, theirs())],
            &save,
        ),
        ("confirmed first save", Rig::new(), lost(KEYS), &save),
    ];
    for (name, rig, nexts, first) in cases {
        let snapshot = rig.snapshot();
        for (line, next) in nexts {
            rig.hub.next(line, next);
        }
        first(&rig, &snapshot);
        let sent = rig.hub.settings_requests("PUT");
        let end = rig.save(&snapshot, ONE, "ours");
        assert_eq!(
            (end.end, end.read_again),
            (SaveEnd::NotSent, true),
            "{name}"
        );
        assert_eq!(rig.hub.settings_requests("PUT"), sent, "{name}");
    }

    // 칸만 달라졌어도 보내지 않는다.
    let rig = Rig::plain();
    let snapshot = rig.snapshot();
    rig.hub.next(CLEAR[0], other("theirs"));
    clear(&rig, &snapshot);
    assert_eq!(rig.save(&snapshot, ONE, "ours").end, SaveEnd::NotSent);
    assert_eq!(rig.hub.settings_requests("PUT"), 0);
}

/// 잠긴 상태에서 본 변경은 그 상태를 암호로 연 뒤에도 남는다.
#[test]
fn a_state_opened_later_is_as_old_as_the_one_it_came_from() {
    let rig = Rig::plain();
    rig.stored(|stored| stored.other_sets_password(PASSWORD));
    let locked = rig.snapshot();
    rig.stored(|stored| stored.other_sets_password("their passphrase"));
    rig.hub.expire_access();
    rig.hub.next(TOKEN, Next::LoseAnswer);
    rig.hub.next(TOKEN, Next::LoseAnswer);
    assert!(rig.clear(&locked, ONE).read_again);
    let opened = unlocked(&rig, &locked);
    assert_eq!(rig.save(&opened, ONE, "ours").end, SaveEnd::NotSent);
    assert_eq!(rig.hub.settings_requests("PUT"), 0);
}

#[test]
fn the_first_save_makes_the_key_state_and_one_slot() {
    let rig = Rig::new();
    let end = rig.save(&rig.snapshot(), TWO, "second");
    assert_eq!((end.end, end.read_again), (SAVED, true));
    assert_eq!(
        (rig.hub.count(KEYS), rig.hub.settings_requests("PUT")),
        (1, 1)
    );
    assert_eq!(rig.stored(|s| s.open(1, None)), Some(document("second")));
    assert_eq!(rig.generations(), [Some(1); 3]);
    assert_eq!(shapes(&rig.snapshot()), ["Empty", "second", "Empty"]);
}

/// 응답을 잃지 않고 거절됐는데 아직 아무도 쓰지 않았으면 한 번만 다시 만든다.
#[test]
fn a_refused_first_save_is_made_again_only_once() {
    let mismatch = || {
        let body = r#"{"code":"account_revision_mismatch"}"#;
        Next::Refuse(409, None, body.to_owned())
    };
    for (times, expected) in [(1, SAVED), (2, KEYS_CHANGED)] {
        let rig = Rig::new();
        let snapshot = rig.snapshot();
        for _ in 0..times {
            rig.hub.next(KEYS, mismatch());
        }
        assert_eq!(rig.save(&snapshot, ONE, "ours").end, expected);
        let [first, second] = &sent(&rig, KEYS)[..] else {
            panic!("two requests");
        };
        assert_ne!(id(first), id(second), "it is another request");
    }

    // 다시 만든 요청이 거절되고 다시 읽지도 못했다.
    let rig = Rig::new();
    let snapshot = rig.snapshot();
    rig.hub.next(KEYS, mismatch());
    rig.hub.next(KEYS, mismatch());
    // 첫 거절 뒤의 읽기는 되고, 둘째 뒤의 읽기는 실패한다.
    rig.hub.next(OVERVIEW, Next::Before(Box::new(|_| {})));
    rig.hub
        .next(OVERVIEW, Next::Refuse(503, None, String::new()));
    assert_eq!(rig.save(&snapshot, ONE, "ours").end, KEYS_CHANGED);
    assert_eq!(rig.hub.count(KEYS), 2);

    // 다시 만든 요청이 거절되고, 다시 읽다가 로그인도 만료됐다. 충돌과 만료를 둘 다 알린다.
    let rig = Rig::new();
    let snapshot = rig.snapshot();
    rig.hub.next(KEYS, mismatch());
    rig.hub.next(KEYS, mismatch());
    rig.hub.next(OVERVIEW, Next::Before(Box::new(|_| {})));
    expire_at(&rig, OVERVIEW);
    let end = rig.save(&snapshot, ONE, "ours");
    let expected = SaveEnd::KeysChanged { login_ended: true };
    assert_eq!((end.end, end.read_again), (expected, false));

    // 처음 거절된 뒤 다시 읽지 못했으면 바뀌었다고 하지 않는다.
    let rig = Rig::new();
    let snapshot = rig.snapshot();
    rig.hub.next(KEYS, mismatch());
    rig.hub
        .next(OVERVIEW, Next::Refuse(503, None, String::new()));
    let end = rig.save(&snapshot, ONE, "ours").end;
    assert_eq!(
        end,
        SaveEnd::Refused {
            reason: Reason::Server,
            login_ended: false
        }
    );
    assert_eq!(rig.hub.count(KEYS), 1);

    // 다른 기기가 먼저 첫 저장을 했다.
    let rig = Rig::new();
    let snapshot = rig.snapshot();
    rig.hub.next(KEYS, other("theirs"));
    assert_eq!(rig.save(&snapshot, TWO, "ours").end, KEYS_CHANGED);
    assert_eq!(rig.hub.count(KEYS), 1);
}

/// 첫 저장의 응답을 잃으면 읽어서 확인한다. 다시 만들지 않는다.
#[test]
fn a_first_save_without_an_answer_is_confirmed_by_reading() {
    let unsure = |login_ended| SaveEnd::Unsure {
        reason: Reason::Server,
        login_ended,
    };
    // 처리는 됐다. 읽은 칸의 세대가 더 높으면 그것을 기억한다.
    let rig = Rig::new();
    let snapshot = rig.snapshot();
    rig.hub.next(KEYS, Next::LoseAnswer);
    rig.hub.next(KEYS, Next::LoseAnswer);
    assert_eq!(rig.save(&snapshot, ONE, "ours").end, SAVED);
    assert_eq!((rig.hub.count(KEYS), rig.hub.count(OVERVIEW)), (2, 2));
    let [first, second] = &sent(&rig, KEYS)[..] else {
        panic!("two sendings");
    };
    assert_eq!(first.body, second.body);

    // 처리되지 않았다.
    let rig = Rig::new();
    let snapshot = rig.snapshot();
    rig.hub.next(KEYS, Next::Cut);
    rig.hub.next(KEYS, Next::Cut);
    let end = rig.save(&snapshot, ONE, "ours");
    assert_eq!((end.end, end.read_again), (unsure(false), true));
    assert_eq!((rig.hub.count(KEYS), rig.hub.count(OVERVIEW)), (2, 2));

    // 확인하다가 만료됐다. 끝난 세션으로 더 보내지 않는다.
    let rig = Rig::new();
    let snapshot = rig.snapshot();
    rig.hub.next(KEYS, Next::Cut);
    rig.hub.next(KEYS, Next::Cut);
    expire_at(&rig, OVERVIEW);
    let end = rig.save(&snapshot, ONE, "ours");
    assert_eq!((end.end, end.read_again), (unsure(true), false));
    assert_eq!((rig.hub.count(KEYS), rig.hub.count(OVERVIEW)), (2, 2));
    assert!(!rig.device.has(Item::Login));

    // Hub가 기다리라고 했으면 확인하지 않는다.
    let rig = Rig::new();
    let snapshot = rig.snapshot();
    rig.hub
        .next(KEYS, Next::Refuse(503, Some(30), String::new()));
    let end = rig.save(&snapshot, ONE, "ours");
    assert_eq!((end.end, end.read_again), (unsure(false), false));
    assert_eq!((rig.hub.count(KEYS), rig.hub.count(OVERVIEW)), (1, 1));
}

/// 연결이 계속 되지 않으면 확인하는 읽기는 하나에서 멈춘다.
#[test]
fn confirming_stops_after_one_read() {
    let rig = Rig::new();
    let snapshot = rig.snapshot();
    rig.hub.next(KEYS, Next::Cut);
    rig.hub.next(KEYS, Next::Cut);
    for _ in 0..5 {
        rig.hub.next(OVERVIEW, Next::Cut);
    }
    let end = rig.save(&snapshot, ONE, "ours");
    assert!(matches!(
        end.end,
        SaveEnd::Unsure {
            login_ended: false,
            ..
        }
    ));
    assert!(!end.read_again);
    assert_eq!((rig.hub.count(KEYS), rig.hub.count(OVERVIEW)), (2, 2));
}

/// 저장의 답이 오기 전에 로그아웃했다. 로그아웃하지 않은 대조는 저장됐다고 알린다.
#[test]
fn a_save_that_ends_after_a_sign_out_is_dropped() {
    for signs_out in [true, false] {
        let rig = Rig::plain();
        let snapshot = rig.snapshot();
        let (held, release) = rig.hub.hold(SAVE[0]);
        let saving = rig.begin_save(&snapshot, ONE, "ours");
        held.recv_timeout(WAIT).expect("the request");
        if signs_out {
            let done = answer(|done| {
                rig.device
                    .account
                    .sign_out(&rig.login, done)
                    .expect("a thread");
            });
            assert!(matches!(wait(&done), SignOutEnd::SignedOut { .. }));
        }
        release.send(()).expect("the hub waits");
        let end = wait(&saving).end;
        assert_eq!(end, if signs_out { SaveEnd::Dropped } else { SAVED });
        let first = if signs_out { Some(1) } else { Some(2) };
        assert_eq!(rig.generations(), [first, Some(1), Some(1)]);
    }
}

fn clear_after(next: Vec<Next>) -> (Rig, ClearEnd) {
    let rig = Rig::plain();
    let snapshot = rig.snapshot();
    for next in next {
        rig.hub.next(CLEAR[0], next);
    }
    let end = rig.clear(&snapshot, ONE);
    assert!(end.read_again);
    (rig, end.end)
}

/// 바로 거절, 응답을 잃은 뒤 거절, 응답 없이 그대로, 응답 없이 달라짐.
#[test]
fn a_clear_tells_what_is_known() {
    let failed = |unsure| ClearEnd::Failed {
        reason: Reason::Server,
        unsure,
        login_ended: false,
    };
    let (rig, end) = clear_after(vec![]);
    assert_eq!(end, CLEARED);
    assert_eq!(rig.generations(), [Some(2), Some(1), Some(1)]);

    let (rig, end) = clear_after(vec![other("theirs")]);
    assert_eq!(end, ClearEnd::Conflict);
    assert_eq!(rig.stored(|s| s.open(0, None)), Some(document("theirs")));

    // 처리되고 답을 잃었다. 다시 보낸 것은 거절되지만 비운 것을 안다.
    let (rig, end) = clear_after(vec![Next::LoseAnswer]);
    assert_eq!((end, rig.hub.count(CLEAR[0])), (CLEARED, 2));

    // 처리되고 답을 잃은 뒤 다른 기기가 저장했다.
    let (rig, end) = clear_after(vec![Next::LoseAfter(Box::new(|stored| {
        stored.other_saves(0, &document("theirs"));
    }))]);
    assert_eq!(end, ClearEnd::ConflictUnsure);
    assert_eq!(rig.hub.count(CLEAR[0]), 2);

    // 답이 없고 아직 그대로다. 늦게 적용될 수 있어 모르는 것이다. 다른 칸이 바뀌어 리비전이 올라도 같다.
    let (rig, end) = clear_after(vec![Next::Cut, Next::Cut]);
    assert_eq!(end, failed(true));
    assert_eq!(rig.hub.count(OVERVIEW), 2);
    let elsewhere = Next::Before(Box::new(|stored| stored.other_saves(1, &document("x"))));
    let rig = Rig::plain();
    let snapshot = rig.snapshot();
    rig.hub.next(CLEAR[0], Next::Cut);
    rig.hub.next(CLEAR[0], Next::Cut);
    rig.hub.next(OVERVIEW, elsewhere);
    assert_eq!(rig.clear(&snapshot, ONE).end, failed(true));

    // 답이 없고 달라졌다.
    let rig = Rig::plain();
    let snapshot = rig.snapshot();
    rig.hub.next(CLEAR[0], Next::Cut);
    rig.hub.next(CLEAR[0], Next::Cut);
    rig.hub.next(OVERVIEW, other("theirs"));
    assert_eq!(rig.clear(&snapshot, ONE).end, ClearEnd::ConflictUnsure);

    // 응답을 두 번 잃었지만 비워져 있다.
    let (rig, end) = clear_after(vec![Next::LoseAnswer, Next::Cut]);
    assert_eq!(end, CLEARED);
    assert_eq!(rig.generations()[0], Some(2));
}

/// 응답을 잃지 않고 거절된 뒤 다시 읽지 못했으면 되지 않은 것은 확실하다. 응답을 한 번이라도 잃었으면 모르는 것이다.
#[test]
fn a_refusal_that_cannot_be_read_again_is_certain() {
    let refuse = |status, after| Next::Refuse(status, after, String::new());
    for (lost, expires) in [(false, false), (false, true), (true, false)] {
        // 거절된 뒤 라이브러리가 읽는 자리다. 저장은 그 칸을, 비우기는 목록을 읽는다.
        for (line, read) in [(SAVE[0], READ[0]), (CLEAR[0], OVERVIEW)] {
            let rig = Rig::plain();
            let snapshot = rig.snapshot();
            if lost {
                rig.hub.next(line, Next::Cut);
            }
            rig.hub.next(line, refuse(412, None));
            if expires {
                expire_at(&rig, read);
            } else {
                for _ in 0..3 {
                    rig.hub.next(read, refuse(503, None));
                }
            }
            let login_ended = expires;
            if line == SAVE[0] {
                let end = rig.save(&snapshot, ONE, "ours");
                let reason = Reason::Server;
                let expected = match lost {
                    false => SaveEnd::Refused {
                        reason,
                        login_ended,
                    },
                    true => SaveEnd::Unsure {
                        reason,
                        login_ended,
                    },
                };
                assert_eq!((end.end, end.read_again), (expected, !expires));
            } else {
                let end = rig.clear(&snapshot, ONE);
                let expected = match lost {
                    false => ClearEnd::Refused {
                        reason: Reason::Server,
                        login_ended,
                    },
                    true => ClearEnd::Failed {
                        reason: Reason::Server,
                        unsure: true,
                        login_ended,
                    },
                };
                assert_eq!((end.end, end.read_again), (expected, !lost && !expires));
            }
        }
    }
}

/// 거절된 뒤 읽지 못한 까닭이 함께 온다. 기다리라는 말을 들었을 때만 바쁘다고 한다.
#[test]
fn a_refusal_tells_why_the_state_could_not_be_read() {
    let refuse = |status, after| Next::Refuse(status, after, String::new());
    type Unread<'a> = &'a dyn Fn(&Rig, &'static str);
    let refused: fn(u16) -> Next = |status| Next::Refuse(status, None, String::new());
    type Case<'a> = (&'a str, fn(u16) -> Next, Unread<'a>, Reason, bool, bool);
    let cases: [Case<'_>; 4] = [
        (
            "no connection",
            Next::Last,
            &|_, _| {},
            Reason::Unreachable,
            false,
            true,
        ),
        (
            "server error",
            refused,
            &|rig, read| {
                for _ in 0..3 {
                    rig.hub.next(read, refuse(500, None));
                }
            },
            Reason::Server,
            false,
            true,
        ),
        (
            "asked to wait",
            refused,
            &|rig, read| rig.hub.next(read, refuse(503, Some(60))),
            Reason::Busy,
            false,
            false,
        ),
        (
            "expired",
            refused,
            &|rig, read| expire_at(rig, read),
            Reason::Server,
            true,
            false,
        ),
    ];
    for (name, answer, unread, reason, login_ended, read_again) in cases {
        for (line, read) in [(SAVE[0], READ[0]), (CLEAR[0], OVERVIEW)] {
            let rig = Rig::plain();
            let snapshot = rig.snapshot();
            rig.hub.next(line, answer(412));
            unread(&rig, read);
            if line == SAVE[0] {
                let end = rig.save(&snapshot, ONE, "ours");
                let refused = SaveEnd::Refused {
                    reason,
                    login_ended,
                };
                assert_eq!((end.end, end.read_again), (refused, read_again), "{name}");
            } else {
                let end = rig.clear(&snapshot, ONE);
                let refused = ClearEnd::Refused {
                    reason,
                    login_ended,
                };
                assert_eq!((end.end, end.read_again), (refused, read_again), "{name}");
            }
        }
    }
}

/// 비웠는지 읽어 보는 것도 실패했다. 한 번 더 읽지 않고, 까닭은 처음 것이다.
#[test]
fn a_clear_that_cannot_be_confirmed_reads_only_once() {
    for expires in [false, true] {
        let rig = Rig::plain();
        let snapshot = rig.snapshot();
        rig.hub.next(CLEAR[0], Next::Cut);
        rig.hub
            .next(CLEAR[0], Next::Refuse(429, None, String::new()));
        if expires {
            expire_at(&rig, OVERVIEW);
        } else {
            rig.hub.next(OVERVIEW, Next::Cut);
        }
        let end = rig.clear(&snapshot, ONE);
        let failed = ClearEnd::Failed {
            reason: Reason::Busy,
            unsure: true,
            login_ended: expires,
        };
        assert_eq!((end.end, end.read_again), (failed, false));
        assert_eq!(rig.hub.count(OVERVIEW), 2);
    }

    // Hub가 기다리라고 했으면 읽지도 않는다.
    let rig = Rig::plain();
    let snapshot = rig.snapshot();
    rig.hub
        .next(CLEAR[0], Next::Refuse(503, Some(30), String::new()));
    let end = rig.clear(&snapshot, ONE);
    assert!(matches!(end.end, ClearEnd::Failed { unsure: true, .. }));
    assert!(!end.read_again);
    assert_eq!(rig.hub.count(OVERVIEW), 1);
    // 처음부터 만료됐으면 바뀐 것이 없다.
    let rig = Rig::plain();
    let snapshot = rig.snapshot();
    expire_at(&rig, CLEAR[0]);
    assert_eq!(rig.clear(&snapshot, ONE).end, ClearEnd::LoginEnded);
}

/// 비우기를 확인하는 사이 다른 기기가 저장했다. 그 저장본은 남는다.
#[test]
fn a_clear_asked_for_an_older_state_keeps_the_new_content() {
    // 이 기기가 그것을 아직 모르면 보여 준 세대로 보내 Hub가 거절하고, 새 상태를 이미 읽었으면 보내지 않는다.
    for read_since in [false, true] {
        let rig = Rig::plain();
        let asked = rig.snapshot();
        rig.stored(|stored| stored.other_saves(0, &document("theirs")));
        if read_since {
            rig.snapshot();
        }
        let expected = if read_since {
            ClearEnd::NotSent
        } else {
            ClearEnd::Conflict
        };
        assert_eq!(rig.clear(&asked, ONE).end, expected);
        assert_eq!(rig.stored(|s| s.open(0, None)), Some(document("theirs")));
        let generations = sent(&rig, CLEAR[0])
            .iter()
            .map(Request::generation)
            .collect::<Vec<_>>();
        assert_eq!(generations, if read_since { vec![] } else { vec![1] });
    }
}

fn fetch(rig: &Rig, snapshot: &Snapshot) -> FetchEnd {
    wait(&rig.begin_fetch(snapshot, ONE))
}

#[test]
fn a_slot_is_read_again_before_it_is_used() {
    let (rig, snapshot) = encrypted();
    let reads = rig.hub.count(READ[0]);
    match fetch(&rig, &snapshot) {
        FetchEnd::Fetched(document) => {
            assert_eq!(document.header().slot_name.as_deref(), Some("first"));
        }
        other => panic!("not fetched: {other:?}"),
    }
    assert_eq!(rig.hub.count(READ[0]), reads + 1);

    // 그사이 바뀌었으면 내용을 주지 않고 새로 읽은 목록을 준다.
    rig.stored(|stored| stored.other_saves(0, &document("theirs")));
    match fetch(&rig, &snapshot) {
        FetchEnd::Moved(now) => assert_eq!(shapes(&now)[0], "theirs"),
        other => panic!("not moved: {other:?}"),
    }
    // 같은 세대와 크기인데 내용만 깨졌다.
    let snapshot = rig.snapshot();
    rig.stored(|stored| {
        let bytes = stored.slots[0].payload.as_mut().expect("full");
        *bytes.last_mut().expect("a byte") ^= 1;
    });
    match fetch(&rig, &snapshot) {
        FetchEnd::Moved(now) => assert_eq!(shapes(&now)[0], "Damaged"),
        other => panic!("not moved: {other:?}"),
    }

    let rig = Rig::plain();
    let snapshot = rig.snapshot();
    rig.hub
        .next(READ[0], Next::Refuse(429, None, String::new()));
    match fetch(&rig, &snapshot) {
        FetchEnd::Failed(error) => assert_eq!(error.reason(), Reason::Busy),
        other => panic!("not failed: {other:?}"),
    }
    // 평문은 봉투가 세대를 지키지 않으므로 바뀐 내용도 열린다. 그래도 누른 것이 아니면 주지 않는다.
    let plain = Rig::plain();
    let pressed = plain.snapshot();
    plain.stored(|stored| stored.other_saves(0, &document("theirs")));
    match fetch(&plain, &pressed) {
        FetchEnd::Moved(now) => assert_eq!(shapes(&now)[0], "theirs"),
        other => panic!("not moved: {other:?}"),
    }
    // 보여 준 뒤 이 기기가 더 새 내용을 보았으면 옛 내용을 주지 않는다.
    let old = rig.stored(|stored| stored.clone());
    rig.stored(|stored| stored.other_saves(0, &document("theirs")));
    rig.snapshot();
    rig.stored(|stored| *stored = old);
    match fetch(&rig, &snapshot) {
        FetchEnd::Moved(now) => assert_eq!(shapes(&now)[0], "Older"),
        other => panic!("not moved: {other:?}"),
    }
}

/// 받기 한 번에 목록을 다시 읽는 것은 한 번이다. 다시 읽은 것도 어긋나면 거기서 끝난다.
#[test]
fn a_fetch_reads_the_overview_again_only_once() {
    let rig = Rig::plain();
    let snapshot = rig.snapshot();
    rig.stored(|stored| stored.other_saves(0, &document("theirs")));
    // 목록을 준 뒤에 또 바뀌어 칸과 어긋난다.
    rig.hub.next(
        OVERVIEW,
        Next::After(Box::new(|stored| stored.other_saves(0, &document("more")))),
    );
    let before = rig.hub.count(OVERVIEW);
    match fetch(&rig, &snapshot) {
        FetchEnd::Failed(error) => assert_eq!(error, ReadError::Mismatch),
        other => panic!("read again: {other:?}"),
    }
    assert_eq!(rig.hub.count(OVERVIEW) - before, 1);
}

/// 암호를 켠 것을 이 기기가 안 뒤에는 그 앞의 평문 상태로 아무것도 보내지 않는다. 쓴 적 없던 계정의 상태도 같다.
#[test]
fn a_state_from_before_the_password_sends_nothing() {
    for rig in [Rig::new(), Rig::plain()] {
        let old = rig.snapshot();
        rig.stored(|stored| stored.other_sets_password(PASSWORD));
        rig.snapshot();
        let end = rig.save(&old, ONE, "in the clear");
        assert_eq!((end.end, end.read_again), (SaveEnd::NotSent, true));
        if old.to_clear(ONE).is_some() {
            let end = rig.clear(&old, ONE);
            assert_eq!((end.end, end.read_again), (ClearEnd::NotSent, true));
        }
        let writes = |method| rig.hub.settings_requests(method);
        assert_eq!((writes("PUT"), writes("DELETE")), (0, 0));
        assert!(writes("GET") > 0);
    }
}

/// 앞의 받기가 도는 동안 다른 칸을 여러 번 누르면 마지막 것만 시작한다.
#[test]
fn only_the_last_waiting_fetch_is_started() {
    let rig = Rig::plain();
    for at in [1, 2] {
        rig.stored(|stored| stored.other_saves(at, &document("more")));
    }
    let snapshot = rig.snapshot();
    let (held, release) = rig.hub.hold(READ[0]);
    let first = rig.begin_fetch(&snapshot, ONE);
    held.recv_timeout(WAIT).expect("the request");
    let before = [1, 2].map(|at| rig.hub.count(READ[at]));
    let second = rig.begin_fetch(&snapshot, TWO);
    let third = rig.begin_fetch(&snapshot, THREE);
    release.send(()).expect("the hub waits");
    let end = |answer: &Receiver<FetchEnd>| wait(answer);
    assert!(matches!(end(&first), FetchEnd::Fetched(_)));
    assert!(matches!(end(&second), FetchEnd::Failed(ReadError::Dropped)));
    assert!(matches!(end(&third), FetchEnd::Fetched(_)));
    let after = [1, 2].map(|at| rig.hub.count(READ[at]));
    assert_eq!(after, [before[0], before[1] + 1]);
}

/// 기록 파일을 쓰지 못해도 메모리의 기록으로 되돌림을 잡는다.
#[test]
fn a_record_that_is_only_in_memory_still_guards() {
    let rig = Rig::plain();
    let snapshot = rig.snapshot();
    let old = rig.stored(|stored| stored.clone());
    let unblock = rig.device.block_record();
    let end = rig.save(&snapshot, ONE, "ours").end;
    assert!(matches!(
        end,
        SaveEnd::Saved {
            record: RecordWrite::InMemory(_)
        }
    ));
    rig.stored(|stored| *stored = old);
    assert_eq!(shapes(&rig.snapshot())[0], "Older");
    unblock();
}

/// 저장을 처리한 뒤 답하기 전에 다른 기기가 바꿔도 저장은 성공이고 다음에 읽을 때 그 변경이 보인다.
#[test]
fn a_change_right_after_a_save_shows_up_in_the_next_read() {
    let rig = Rig::plain();
    let snapshot = rig.snapshot();
    let theirs = |stored: &mut Stored| stored.other_saves(0, &document("theirs"));
    rig.hub.next(SAVE[0], Next::After(Box::new(theirs)));
    assert_eq!(rig.save(&snapshot, ONE, "ours").end, SAVED);
    assert_eq!(rig.generations()[0], Some(2));
    assert_eq!(shapes(&rig.snapshot())[0], "theirs");
    assert_eq!(rig.generations()[0], Some(3));
}
