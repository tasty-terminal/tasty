//! 손상된 칸을 비웠지만 하려던 변경은 되지 않은 뒤의 말.

use std::sync::mpsc::channel;

use serde_json::json;
use tasty_hub_account::{ChangeEnd, Finished, SlotShape};
use tasty_ui_widgets::{HubConflict, HubHeldKey, HubReason};

use super::fake::OVERVIEW;
use super::key_tests::{FIRST, KEYS, NEXT, THEIRS, change, enable, enter, loses_the_cleaning};
use super::result_tests::filled;
use super::stored::document;
use super::*;

const CLEAR_1: &str = "DELETE /api/v1/me/settings/slots/1";
const CLEAR_2: &str = "DELETE /api/v1/me/settings/slots/2";

/// 첫 칸이 손상돼 켜기 전에 비울지 묻는 기기. 비우기 전의 목록도 준다.
fn asks_to_clean() -> (Rig, Listed) {
    asks_to_clean_before(filled().0, enable(FIRST))
}

fn asks_to_clean_before(mut rig: Rig, input: KeyInput) -> (Rig, Listed) {
    rig.hub
        .stored(|stored| stored.set(0, Some(b"broken".to_vec())));
    let listed = rig.read_again();
    rig.run_keys(&listed, input);
    assert!(matches!(rig.state().keys.step, KeyStep::Damaged { .. }));
    (rig, listed)
}

/// 손상된 칸을 묻던 팝업을 닫으면 작업을 그만두고 새로 읽는다. 묻는 동안 달라진 것이 보인다.
#[test]
fn leaving_the_question_about_damaged_slots_reads_again() {
    let (mut rig, listed) = asks_to_clean();
    rig.hub.stored(|stored| stored.set(0, None));
    rig.ask(HubAsks {
        close_key_work: true,
        ..HubAsks::default()
    });
    assert_eq!(rig.state().keys.step, KeyStep::Idle);
    assert_eq!(rig.state().slots, SlotsState::Loading);
    assert_ne!(rig.listed(), listed);
    assert_eq!((rig.hub.count(CLEAR_1), rig.hub.count(KEYS)), (0, 0));
}

fn clean(rig: &mut Rig) {
    rig.ask(HubAsks {
        clean_slots: true,
        ..HubAsks::default()
    });
}

/// 칸을 비우고 보낸 변경이 다른 기기의 변경에 막혀 거절됐다. 그 알림은 아직 보지 않았다.
fn cleared_but_refused() -> (Rig, Listed) {
    refuses_after_cleaning(asks_to_clean())
}

fn refuses_after_cleaning((mut rig, listed): (Rig, Listed)) -> (Rig, Listed) {
    rig.hub.refuse(KEYS, 409, "{}");
    let (held, release) = rig.hub.hold(KEYS);
    clean(&mut rig);
    held.recv_timeout(WAIT).expect("the change");
    let theirs = document("theirs", "");
    rig.hub.stored(|stored| stored.other_saves(1, &theirs));
    drop(release);
    rig.until("the end", |state| {
        !state.keys.is_working() && state.slots != SlotsState::Loading
    });
    rig.hub.accept(KEYS);
    assert_eq!(rig.hub.count(CLEAR_1), 1);
    assert_eq!(rig.state().conflict, cleared());
    (rig, listed)
}

fn cleared() -> Option<HubConflict> {
    Some(HubConflict {
        cleared: true,
        ..HubConflict::default()
    })
}

/// 거절할 상태를 읽은 때의 말. 비운 칸이 없으면 막힌 화면만 말하고, 응답을 잃었으면 바뀌었다고도 하지 않는다. 새 복구 키는
/// 계속 든다.
#[test]
fn a_refused_state_after_a_cleaning_says_only_what_is_known() {
    for damaged in [true, false] {
        for lost in [true, false] {
            let (mut rig, listed) = if damaged { asks_to_clean() } else { filled() };
            if lost {
                rig.hub.cut(KEYS, true);
                rig.hub.cut(KEYS, true);
            } else {
                rig.hub.refuse(KEYS, 409, "{}");
            }
            let (held, release) = rig.hub.hold(KEYS);
            if damaged {
                clean(&mut rig);
            } else {
                rig.begin_keys(&listed, enable(FIRST));
            }
            held.recv_timeout(WAIT).expect("the change");
            let newer = json!({ "v": 9, "mode": "plain", "key_epoch": 9 });
            rig.hub.stored(|stored| stored.key_state = Some(newer));
            drop(release);
            rig.until("the end", |state| {
                !state.keys.is_working() && state.slots != SlotsState::Loading
            });
            let what = format!("{damaged} {lost}");
            assert!(rig.listed().snapshot.block().is_some(), "{what}");
            let told = HubConflict {
                unsure: lost,
                cleared: true,
                same: lost,
                held: lost.then_some(HubHeldKey::First),
                ..HubConflict::default()
            };
            assert_eq!(rig.state().conflict, damaged.then_some(told), "{what}");
            assert_eq!(rig.service.held.attempts.has_pending(), lost, "{what}");
            assert_eq!(rig.key(), None, "{what}");
        }
    }
}

/// 다음 암호 변경이 확정되면 앞에서 비운 것을 말하지 않는다. 되지 않았으면 남는다.
#[test]
fn a_cleaning_is_not_told_after_a_later_change_was_made() {
    for made in [true, false] {
        let (mut rig, old) = cleared_but_refused();
        rig.events();
        let now = rig.listed();
        rig.run_keys(if made { &now } else { &old }, enable(NEXT));
        assert_eq!(rig.key().is_some(), made);
        assert_eq!(rig.state().conflict, if made { None } else { cleared() });
        assert_eq!(rig.events(), []);
        rig.read_again();
        assert_eq!(rig.state().conflict, if made { None } else { cleared() });
    }

    // 모두 비우기는 성공을 알린다. 켠 암호가 있어야 할 수 있다.
    let (rig, _) = Rig::encrypted();
    rig.hub.stored(|stored| stored.unlock(FIRST));
    let (mut rig, _) = refuses_after_cleaning(asks_to_clean_before(rig, change(NEXT)));
    rig.events();
    let now = rig.listed();
    rig.run_keys(&now, KeyInput::StartOver);
    assert_eq!(rig.state().conflict, None);
    assert_eq!(rig.events(), [HubEvent::AllCleared]);
}

/// 암호 변경이 확정된 것이 아니면 비웠다는 말을 지우지 않는다.
#[test]
fn a_cleaning_stays_told_after_other_work() {
    // 칸을 비움.
    let (mut rig, _) = cleared_but_refused();
    let now = rig.listed();
    rig.begin_clear(&now, 2);
    rig.until("the slot", |state| {
        state.clearing.is_empty() && state.slots != SlotsState::Loading
    });
    assert!(rig.hub.stored(|stored| stored.slots[1].payload.is_none()));
    assert_eq!(rig.state().conflict, cleared());

    // 칸에 저장함.
    let (mut rig, _) = cleared_but_refused();
    let now = rig.listed();
    let saved = rig.saves_to(&now, 1);
    assert!(saved, "it was saved");
    assert_eq!(rig.state().conflict, cleared());

    // 다른 기기가 암호를 켰고, 그 암호를 입력함.
    let (mut rig, _) = cleared_but_refused();
    rig.hub.stored(|stored| stored.other_sets_password(THEIRS));
    let locked = rig.read_again();
    assert_eq!(rig.state().conflict, cleared());
    rig.run_keys(&locked, enter(THEIRS));
    let sharing = rig.listed().snapshot.sharing();
    assert_eq!(sharing, Some(tasty_hub_account::Sharing::Encrypted));
    assert_eq!(rig.state().conflict, cleared());

    // 다음 변경이 실패하고 읽지도 못함.
    let (mut rig, _) = cleared_but_refused();
    let now = rig.listed();
    rig.hub.refuse(KEYS, 503, "{}");
    rig.hub.refuse(OVERVIEW, 503, "{}");
    rig.run_keys(&now, enable(NEXT));
    assert!(rig.state().conflict.is_some_and(|told| told.cleared));
}

/// 목록 전체를 거절해도 보지 않은 비웠다는 말은 남는다. 새로 말할 것은 목록이 보이지 않는다는 것뿐이다.
#[test]
fn a_refused_list_keeps_that_a_slot_was_cleared() {
    let (mut rig, _) = cleared_but_refused();
    let newer = json!({ "v": 9, "mode": "plain", "key_epoch": 9 });
    rig.hub.stored(|stored| stored.key_state = Some(newer));
    assert!(rig.read_again().snapshot.block().is_some());
    assert_eq!(rig.state().conflict, cleared());
}

/// 비운 뒤 실패를 말하는 팝업에서 새 목록이 오기 전에 다시 눌렀는데 키 저장소가 막히면, 닫고 목록이 온 뒤에 비웠다고 말한다.
#[test]
fn pressing_again_before_a_blocked_key_store_keeps_that_a_slot_was_cleared() {
    let (mut rig, _) = asks_to_clean();
    let (sending, sent) = rig.hub.hold(KEYS);
    rig.hub.refuse(KEYS, 400, "{}");
    clean(&mut rig);
    sending.recv_timeout(WAIT).expect("the change");
    let (reading, read) = rig.hub.hold(OVERVIEW);
    drop(sent);
    rig.until("the failure", |state| !state.keys.is_working());
    reading.recv_timeout(WAIT).expect("the list");
    let KeyStep::Told { told, listed, .. } = rig.state().keys.step.clone() else {
        panic!("{:?}", rig.state().keys.step);
    };
    assert!(matches!(told, KeyTold::Failed { cleared: true, .. }));
    rig.begin_keys(&listed, enable(FIRST));
    assert!(rig.state().keys.is_working());
    rig.fail_the_read(ReadError::KeyStore(denied()));
    assert_eq!(rig.state().keys.step, KeyStep::Idle);
    assert_eq!(rig.state().slots, SlotsState::KeyStore(denied()));
    assert_eq!(rig.state().conflict, None);
    drop(read);
    rig.read_again();
    assert_eq!(rig.state().conflict, cleared());
    assert_eq!(rig.hub.count(KEYS), 1);
}

/// 비운 뒤 보내지 않고 멈췄다. 달라진 것이 비운 칸뿐이면 팝업에 남고, 다른 칸도 바뀌었으면 충돌이다.
#[test]
fn a_change_not_sent_after_a_cleaning_is_a_conflict_when_another_slot_changed() {
    for other in [false, true] {
        let (mut rig, _) = asks_to_clean();
        rig.hub.refuse(KEYS, 400, "{}");
        clean(&mut rig);
        // 먼저 온 다른 답은 그대로 두고 이 작업의 답만 바꾼다.
        let mut earlier = Vec::new();
        let (session, number, finished, own) = loop {
            match rig.service.answers_rx.recv_timeout(WAIT).expect("the end") {
                Answer::KeysChanged(session, number, finished, None, own) => {
                    break (session, number, finished, own);
                }
                other => earlier.push(other),
            }
        };
        for answer in earlier {
            rig.answer(answer);
        }
        assert!(matches!(
            finished.end,
            ChangeEnd::Failed { cleared: true, .. }
        ));
        if other {
            let theirs = document("theirs", "");
            rig.hub.stored(|stored| stored.other_saves(1, &theirs));
        }
        let end = Finished {
            end: ChangeEnd::NotSent { cleared: true },
            read_again: true,
        };
        rig.answer(Answer::KeysChanged(session, number, end, None, own));
        rig.until("the list", |state| {
            !state.keys.is_working() && state.slots != SlotsState::Loading
        });
        if other {
            assert_eq!(rig.state().keys.step, KeyStep::Idle);
        } else {
            let failed = KeyTold::Failed {
                reason: None,
                cleared: true,
            };
            assert_eq!(rig.told(), &failed);
        }
        assert_eq!(rig.state().conflict, other.then(cleared).flatten());
        if !other {
            // 팝업의 바탕은 이제 비운 뒤의 목록이다. 키 저장소가 막혀 닫혀도 보내지 않은 것을 모른다고 하지 않는다.
            rig.refresh();
            rig.fail_the_read(ReadError::KeyStore(denied()));
            assert_eq!(rig.state().keys.step, KeyStep::Idle);
            rig.read_again();
            assert_eq!(rig.state().conflict, cleared());
        }
    }
}

/// 비운 뒤 답을 잃은 변경이 된 것을 확인해 키를 보였으면, 이어서 읽지 못하거나 목록 전체를 거절해도 되었는지 모른다고 하지
/// 않는다.
#[test]
fn a_change_whose_key_is_shown_is_not_told_as_unsure() {
    for listed_before in [false, true] {
        for refused in [false, true] {
            let what = format!("{listed_before} {refused}");
            let (mut rig, _) = asks_to_clean();
            // 요청이 늦게 닿거나, 바로 됐지만 답을 잃고 읽지도 못한다.
            rig.hub.cut(KEYS, !listed_before);
            rig.hub.cut(KEYS, !listed_before);
            if listed_before {
                clean(&mut rig);
            } else {
                let (sending, sent) = rig.hub.hold(KEYS);
                clean(&mut rig);
                sending.recv_timeout(WAIT).expect("the change");
                rig.hub.refuse(OVERVIEW, 503, "{}");
                drop(sent);
            }
            rig.until("the end", |state| {
                !state.keys.is_working() && state.slots != SlotsState::Loading
            });
            let unsure = rig.state().conflict.is_some_and(|told| told.unsure);
            assert_eq!(unsure, listed_before, "{what}");
            rig.hub.accept(OVERVIEW);
            if listed_before {
                assert_eq!(rig.hub.arrives(KEYS, 0), 200);
            }
            let login = rig.service.login.clone().expect("a login");
            let (sender, read) = channel();
            login.read(Vec::new(), move |result| drop(sender.send(result)));
            let read = read.recv_timeout(WAIT).expect("an answer");
            if refused {
                let newer = json!({ "v": 9, "mode": "plain", "key_epoch": 9 });
                rig.hub.stored(|stored| stored.key_state = Some(newer));
            } else {
                rig.hub.refuse(OVERVIEW, 503, "{}");
            }
            rig.service.reads += 1;
            rig.answer(Answer::Read(rig.service.reads, read));
            assert!(rig.key().is_some(), "{what}");
            assert_eq!(rig.state().conflict, None, "{what}");
            rig.until("the list", |state| state.slots != SlotsState::Loading);
            assert_eq!(rig.state().conflict, None, "{what}");
        }
    }
}

/// 비운 뒤 새 목록이 오기 전에 모두 비우기로 넘어갔으면 이 컴퓨터가 비운 칸도 물은 때와 다른 것이다. 보내지 않는다.
#[test]
fn emptying_everything_is_not_carried_over_a_cleaning() {
    let (rig, _) = Rig::encrypted();
    let (mut rig, _) = asks_to_clean_before(rig, change(NEXT));
    let (sending, sent) = rig.hub.hold(KEYS);
    rig.hub.refuse(KEYS, 400, "{}");
    clean(&mut rig);
    sending.recv_timeout(WAIT).expect("the change");
    let (reading, read) = rig.hub.hold(OVERVIEW);
    drop(sent);
    rig.until("the failure", |state| !state.keys.is_working());
    reading.recv_timeout(WAIT).expect("the list");
    let KeyStep::Told { listed, .. } = rig.state().keys.step.clone() else {
        panic!("{:?}", rig.state().keys.step);
    };
    rig.hub.accept(KEYS);
    let before = rig.hub.count(KEYS);
    rig.begin_keys(&listed, KeyInput::StartOver);
    drop(read);
    rig.until("the end", |state| {
        !state.keys.is_working() && state.slots != SlotsState::Loading
    });
    assert_eq!(rig.hub.count(KEYS), before);
    assert_eq!(rig.state().conflict, cleared());
}

fn close(rig: &mut Rig) {
    rig.ask(HubAsks {
        close_key_work: true,
        ..HubAsks::default()
    });
}

/// 비운 뒤 읽지 못한 것을 말하던 팝업을 닫으면 새로 읽는다. 비우기 전의 목록을 지금 상태로 두지 않고, 읽지 못하면 그 까닭을
/// 보인다. 비우기나 변경은 다시 보내지 않는다.
#[test]
fn closing_a_failure_after_a_cleaning_reads_again() {
    for then in ["read", "unread", "key store"] {
        let (mut rig, listed) = asks_to_clean();
        rig.hub.refuse(OVERVIEW, 503, "{}");
        clean(&mut rig);
        rig.until("the end", |state| !state.keys.is_working());
        let failed = KeyTold::Failed {
            reason: Some(HubReason::Server),
            cleared: true,
        };
        assert_eq!(rig.told(), &failed, "{then}");
        if then != "unread" {
            rig.hub.accept(OVERVIEW);
        }
        close(&mut rig);
        assert_eq!(rig.state().keys.step, KeyStep::Idle, "{then}");
        assert_eq!(rig.state().slots, SlotsState::Loading, "{then}");
        match then {
            "read" => {
                let now = rig.listed();
                assert_ne!(now, listed);
                let slots = now.snapshot.slots().expect("the slots");
                assert!(matches!(slots[0].shape, SlotShape::Empty));
            }
            "unread" => {
                rig.until("the end", |state| state.slots != SlotsState::Loading);
                let failed = matches!(rig.state().slots, SlotsState::Failed(_));
                assert!(failed, "{:?}", rig.state().slots);
            }
            _ => {
                rig.fail_the_read(ReadError::KeyStore(denied()));
                assert_eq!(rig.state().slots, SlotsState::KeyStore(denied()));
            }
        }
        let sent = (rig.hub.count(CLEAR_1), rig.hub.count(KEYS));
        assert_eq!(sent, (1, 0), "{then}");
    }
}

/// 이 컴퓨터가 바꾼 것이 없거나 이미 읽지 못한 까닭이 보이면, 실패를 닫아도 읽지 않는다.
#[test]
fn closing_a_failure_reads_nothing_when_the_page_is_current() {
    let (mut rig, listed) = Rig::encrypted();
    rig.run_keys(
        &listed,
        KeyInput::Renew(tasty_hub_account::Password::new(NEXT)),
    );
    assert_eq!(rig.told(), &KeyTold::Wrong);
    let reads = rig.hub.count(OVERVIEW);
    close(&mut rig);
    assert!(matches!(rig.state().slots, SlotsState::Loaded(_)));
    assert_eq!(rig.hub.count(OVERVIEW), reads);

    let (mut rig, _) = asks_to_clean();
    rig.hub.refuse(OVERVIEW, 503, "{}");
    clean(&mut rig);
    rig.until("the end", |state| !state.keys.is_working());
    rig.refresh();
    rig.until("the failure", |state| {
        matches!(state.slots, SlotsState::Failed(_))
    });
    let reads = rig.hub.count(OVERVIEW);
    close(&mut rig);
    assert!(matches!(rig.state().slots, SlotsState::Failed(_)));
    assert_eq!(rig.hub.count(OVERVIEW), reads);
}

/// 로그인은 그대로인데 비우던 작업의 답이 버려졌으면 새로 읽는다. 비우기 전의 목록을 지금 상태로 두지 않고, 이 작업이 비운
/// 칸이라고 말한다.
#[test]
fn a_cleaning_whose_answer_was_dropped_reads_again() {
    for read in [true, false] {
        let (mut rig, listed) = asks_to_clean();
        rig.hub.refuse(KEYS, 400, "{}");
        let (held, release) = rig.hub.hold(CLEAR_1);
        clean(&mut rig);
        held.recv_timeout(WAIT).expect("the clearing");
        if !read {
            rig.hub.refuse(OVERVIEW, 503, "{}");
        }
        rig.keys_end(ChangeEnd::Dropped, false);
        assert_eq!(rig.state().keys.step, KeyStep::Idle);
        assert_eq!(rig.state().slots, SlotsState::Loading);
        drop(release);
        rig.until("the end", |state| state.slots != SlotsState::Loading);
        if read {
            let now = rig.listed();
            assert_ne!(now, listed);
            let slots = now.snapshot.slots().expect("the slots");
            assert!(matches!(slots[0].shape, SlotShape::Empty));
        } else {
            let failed = matches!(rig.state().slots, SlotsState::Failed(_));
            assert!(failed, "{:?}", rig.state().slots);
        }
        if !read {
            assert!(rig.state().conflict.is_some_and(|told| told.unsure));
            rig.hub.accept(OVERVIEW);
            rig.read_again();
        }
        assert_eq!(rig.state().conflict, cleared());
        assert_eq!(rig.events(), []);
        assert_eq!(rig.hub.count(CLEAR_1), 1);
    }
}

/// 닫힌 작업이 비운 것을 한 번 알린 뒤에는, 같은 칸을 버튼으로 비운 것을 그 작업의 것으로 알리지 않는다.
#[test]
fn a_slot_cleared_later_by_its_button_is_not_told_as_the_closed_work() {
    let mut rig = loses_the_cleaning(false);
    rig.refresh();
    rig.fail_the_read(ReadError::KeyStore(denied()));
    assert_eq!(rig.state().keys.step, KeyStep::Idle);
    rig.hub.accept(OVERVIEW);
    rig.hub.stored(|stored| stored.set(0, None));
    rig.read_again();
    assert_eq!(rig.state().conflict, cleared());
    assert_eq!(rig.events(), []);

    rig.hub
        .stored(|stored| stored.other_saves(0, &document("again", "")));
    let listed = rig.read_again();
    rig.hub.cut(CLEAR_1, false);
    rig.hub.cut(CLEAR_1, false);
    rig.hub.refuse(OVERVIEW, 503, "{}");
    rig.begin_clear(&listed, 1);
    rig.until("the slot", |state| {
        state.clearing.is_empty() && state.slots != SlotsState::Loading
    });
    rig.events();
    rig.hub.accept(OVERVIEW);
    rig.hub.stored(|stored| stored.set(0, None));
    rig.read_again();
    assert_eq!(rig.events(), [HubEvent::Cleared(1)]);
}

/// 손상된 두 칸 가운데 앞 칸을 비우고 멈춰, 남은 칸을 묻는다.
fn asks_about_the_second_slot() -> Rig {
    let (mut rig, _) = filled();
    rig.hub.stored(|stored| {
        stored.set(0, Some(b"broken".to_vec()));
        stored.set(1, Some(b"broken".to_vec()));
    });
    let listed = rig.read_again();
    rig.run_keys(&listed, enable(FIRST));
    rig.hub.refuse(CLEAR_2, 429, "{}");
    rig.hub.refuse(OVERVIEW, 503, "{}");
    clean(&mut rig);
    rig.until("the end", |state| !state.keys.is_working());
    let KeyStep::Damaged { slots, .. } = &rig.state().keys.step else {
        panic!("{:?}", rig.state().keys.step);
    };
    assert_eq!(slots.iter().map(|slot| slot.n).collect::<Vec<_>>(), [2]);
    rig.hub.accept(OVERVIEW);
    rig.hub.accept(CLEAR_2);
    rig
}

/// 앞 칸을 비우고 남은 칸을 묻는 동안 새 목록이 와도, 이 작업이 비운 것을 남의 변경으로 보지 않는다.
#[test]
fn a_list_during_the_question_keeps_what_this_work_cleared() {
    let mut rig = asks_about_the_second_slot();
    rig.read_again();
    assert!(matches!(rig.state().keys.step, KeyStep::Damaged { .. }));

    // 이어서 비우기 전에 멈췄다.
    rig.hub.refuse(CLEAR_2, 429, "{}");
    let (held, release) = rig.hub.hold(CLEAR_2);
    clean(&mut rig);
    held.recv_timeout(WAIT).expect("the clearing");
    rig.keys_end(ChangeEnd::NotSent { cleared: true }, false);
    drop(release);
    rig.until("the list", |state| {
        !state.keys.is_working() && state.slots != SlotsState::Loading
    });
    let failed = KeyTold::Failed {
        reason: None,
        cleared: true,
    };
    assert_eq!(rig.told(), &failed);
    assert_eq!(rig.state().conflict, None);
}

/// 앞 칸을 비운 뒤 남은 칸을 비우던 답이 버려져도, 앞서 비운 것을 말한다. 남은 칸은 그대로일 수 있다.
#[test]
fn a_dropped_answer_keeps_what_was_cleared_before_it() {
    let mut rig = asks_about_the_second_slot();
    rig.hub.refuse(CLEAR_2, 429, "{}");
    let (held, release) = rig.hub.hold(CLEAR_2);
    clean(&mut rig);
    held.recv_timeout(WAIT).expect("the clearing");
    rig.keys_end(ChangeEnd::Dropped, false);
    drop(release);
    rig.until("the list", |state| state.slots != SlotsState::Loading);
    let told = rig.state().conflict.expect("words");
    assert!(told.cleared, "{told:?}");
}
