//! 암호의 팝업이 떠 있는 동안 계정이 달라진 때와, 키 저장소가 막힌 때.

use serde_json::json;
use tasty_hub_account::{ChangeEnd, KeyTask, Password, ReadError, Sharing};
use tasty_ui_widgets::HubConflict;

use super::super::key_state::KeyPopupFate::{self, Ends, Moved, Stays};
use super::fake::OVERVIEW;
use super::key_tests::{
    FIRST, KEYS, NEXT, THEIRS, change, disable, enable, enter, loses_the_cleaning, moved, renew,
};
use super::result_tests::filled;
use super::stored::{Stored, document};
use super::*;

const POPUPS: [KeyWork; 5] = [
    KeyWork::Task(KeyTask::Enable),
    KeyWork::Task(KeyTask::Change),
    KeyWork::Task(KeyTask::Renew),
    KeyWork::Task(KeyTask::Disable),
    KeyWork::Enter,
];

fn untouched() -> Option<HubConflict> {
    Some(HubConflict {
        untouched: true,
        ..HubConflict::default()
    })
}

fn saves(rig: &Rig) {
    let newer = document("newer", "");
    rig.hub.stored(|stored| stored.other_saves(1, &newer));
}

/// 첫 칸을 옛 내용으로 되돌린다.
fn goes_back(rig: &mut Rig) -> Listed {
    let before = rig.hub.stored(|stored| stored.slots[0].clone());
    let newer = document("newer", "");
    rig.hub.stored(|stored| stored.other_saves(0, &newer));
    rig.read_again();
    rig.hub.stored(|stored| stored.slots[0] = before);
    rig.read_again()
}

fn refused(rig: &mut Rig) -> Listed {
    let newer = json!({ "v": 9, "mode": "plain", "key_epoch": 9 });
    rig.hub.stored(|stored| stored.key_state = Some(newer));
    rig.read_again()
}

/// 키 상태가 처음인 것부터 셋이다. 꺼짐, 켜짐, 다시 꺼짐.
struct States {
    off: Listed,
    on: Listed,
    /// 켠 암호를 바꾼 상태.
    other_key: Listed,
    off_again: Listed,
    locked: Listed,
    locked_again: Listed,
}

fn states() -> States {
    let (mut rig, off) = filled();
    rig.run_keys(&off, enable(FIRST));
    let on = rig.listed();
    rig.run_keys(&on, renew());
    let other_key = rig.listed();
    let (mut rig, on_again) = Rig::encrypted();
    rig.run_keys(&on_again, disable());
    let off_again = rig.listed();
    let (mut rig, _) = filled();
    rig.hub.stored(|stored| stored.other_sets_password(THEIRS));
    let locked = rig.read_again();
    rig.hub.stored(|stored| stored.other_sets_password(NEXT));
    let locked_again = rig.read_again();
    States {
        off,
        on,
        other_key,
        off_again,
        locked,
        locked_again,
    }
}

/// 이 상태를 보고 연 팝업마다 어떻게 되는지. `made`면 이 컴퓨터가 앞서 보낸 변경이 이 목록에서 확인됐다.
#[track_caller]
fn check(asked: &Listed, now: &Listed, made: bool, wanted: &[(&[KeyWork], KeyPopupFate)]) {
    let (mut asked, mut now) = (asked.clone(), now.clone());
    (asked.number, now.number) = (1, 2);
    for (works, fate) in wanted {
        for work in *works {
            let made_in = if made { 2 } else { 0 };
            assert_eq!(work.popup_fate(&asked, &now, made_in), *fate, "{work:?}");
        }
    }
}

/// 버튼을 누르지 않은 동안 새 목록이 온 때의 표. 다른 까닭으로 읽지 못한 때는 창의 시험에 있다.
#[test]
fn a_popup_stays_while_its_work_can_be_done() {
    let (turn_on, changes, enters) = (&POPUPS[..1], &POPUPS[1..4], &POPUPS[4..]);
    let s = states();

    // 칸만 바뀜.
    let (mut rig, before) = filled();
    saves(&rig);
    check(&before, &rig.read_again(), false, &[(turn_on, Stays)]);
    let (mut rig, before) = Rig::encrypted();
    rig.hub.stored(|stored| stored.unlock(FIRST));
    saves(&rig);
    check(&before, &rig.read_again(), false, &[(changes, Stays)]);
    let (mut rig, _) = filled();
    rig.hub.stored(|stored| stored.other_sets_password(THEIRS));
    let before = rig.read_again();
    saves(&rig);
    check(&before, &rig.read_again(), false, &[(enters, Stays)]);

    // 키 상태가 바뀌었고 꺼져 있음. 첫 저장이 키 상태를 만든 것도 같다.
    let unused = Rig::signed_in().listed();
    assert_eq!(unused.snapshot.sharing(), Some(Sharing::Unused));
    check(&unused, &s.off, false, &[(turn_on, Stays)]);
    check(&s.off, &s.off_again, false, &[(turn_on, Stays)]);
    check(&s.on, &s.off_again, false, &[(changes, Moved)]);
    check(&s.locked, &s.off_again, false, &[(enters, Moved)]);

    // 다른 곳에서 켜졌거나 키가 바뀌어 잠김.
    check(&s.off, &s.locked, false, &[(turn_on, Moved)]);
    check(&s.on, &s.locked_again, false, &[(changes, Moved)]);
    check(&s.locked, &s.locked_again, false, &[(enters, Stays)]);

    // 이 컴퓨터의 앞선 변경이 적용됨.
    check(&s.off, &s.on, true, &[(turn_on, Ends)]);
    for now in [&s.other_key, &s.off_again] {
        check(&s.on, now, true, &[(changes, Ends)]);
    }
    check(&s.locked, &s.off_again, true, &[(enters, Ends)]);
    check(&s.locked, &s.other_key, true, &[(enters, Ends)]);

    // 이 컴퓨터의 키만 없어짐.
    check(&s.on, &s.locked, false, &[(changes, Ends)]);

    // 이전 상태인 칸이 생김.
    let (mut rig, before) = filled();
    check(&before, &goes_back(&mut rig), false, &[(turn_on, Ends)]);
    let (mut rig, before) = Rig::encrypted();
    rig.hub.stored(|stored| stored.unlock(FIRST));
    check(&before, &goes_back(&mut rig), false, &[(changes, Ends)]);
    let (mut rig, _) = filled();
    rig.hub.stored(|stored| stored.other_sets_password(THEIRS));
    let before = rig.read_again();
    check(&before, &goes_back(&mut rig), false, &[(enters, Stays)]);

    // 목록을 거절함.
    let refused = refused(&mut rig);
    assert!(refused.snapshot.block().is_some());
    check(&s.off, &refused, false, &[(turn_on, Ends)]);
    check(&s.on, &refused, false, &[(changes, Ends)]);
    check(&s.locked, &refused, false, &[(enters, Ends)]);
}

/// 암호 입력을 누른 뒤 꺼진 것을 알면 제목만 남긴다. 목록을 거절했으면 페이지가 말하므로 알리지 않는다.
#[test]
fn entering_the_password_of_an_account_without_one_is_told() {
    let (mut rig, _) = filled();
    rig.hub.stored(|stored| stored.other_sets_password(THEIRS));
    let locked = rig.read_again();
    rig.hub.stored(Stored::other_turns_off);
    rig.read_again();
    rig.run_keys(&locked, enter(THEIRS));
    assert_eq!(rig.state().keys.step, KeyStep::Idle);
    assert_eq!(rig.state().conflict, untouched());
    assert_eq!((rig.hub.count(KEYS), rig.events()), (0, vec![]));

    let (mut rig, _) = filled();
    rig.hub.stored(|stored| stored.other_sets_password(THEIRS));
    let locked = rig.read_again();
    refused(&mut rig);
    rig.run_keys(&locked, enter(THEIRS));
    assert_eq!(rig.state().keys.step, KeyStep::Idle);
    assert_eq!(rig.state().conflict, None);
}

/// 누르지 않은 사이의 변경은 제목만 두고, 다른 충돌이 있으면 그 말을 따른다. 본 뒤에 새로 읽으면 사라진다.
#[test]
fn a_change_met_by_an_open_popup_joins_the_other_conflicts() {
    for with_another in [false, true] {
        let (mut rig, listed) = filled();
        rig.hub.stored(|stored| stored.other_sets_password(THEIRS));
        let now = rig.read_again();
        if with_another {
            rig.run_keys(&listed, enable(FIRST));
            assert_eq!(rig.state().conflict, moved(false));
            // 이미 본 알림이어도 지우지 않고 합친다.
            rig.saw();
        }
        rig.ask(HubAsks {
            close_key_work: true,
            keys_moved: Some(now),
            ..HubAsks::default()
        });
        let told = if with_another {
            moved(false)
        } else {
            untouched()
        };
        assert_eq!(rig.state().conflict, told);
        rig.read_again();
        assert_eq!(rig.state().conflict, told, "it was not seen");
        rig.saw();
        rig.read_again();
        assert_eq!(rig.state().conflict, None);
    }
}

/// 보내지 않고 멈춘 뒤 키 저장소가 막히면 팝업을 닫고 페이지가 말한다. 비운 칸이 있으면 목록이 온 뒤에 말한다. 까닭이 다른
/// 실패는 팝업에 남는다.
#[test]
fn a_blocked_key_store_ends_the_popup() {
    for cleared in [false, true] {
        for blocked in [false, true] {
            let (mut rig, listed) = filled();
            let (held, release) = rig.hub.hold(KEYS);
            rig.hub.refuse(KEYS, 400, "{}");
            rig.begin_keys(&listed, enable(NEXT));
            held.recv_timeout(WAIT).expect("the request");
            rig.keys_end(ChangeEnd::NotSent { cleared }, true);
            drop(release);
            rig.fail_the_read(if blocked {
                ReadError::KeyStore(denied())
            } else {
                ReadError::Dropped
            });
            assert_eq!(rig.state().conflict, None);
            if !blocked {
                assert!(matches!(rig.told(), KeyTold::Failed { .. }));
                continue;
            }
            assert_eq!(rig.state().keys.step, KeyStep::Idle);
            assert_eq!(rig.state().slots, SlotsState::KeyStore(denied()));
            if cleared {
                saves(&rig);
            }
            rig.read_again();
            let told = HubConflict {
                cleared,
                ..HubConflict::default()
            };
            assert_eq!(rig.state().conflict, cleared.then_some(told));
        }
    }
}

/// 실패를 말하는 팝업도 키 저장소가 막히면 닫힌다. 버튼을 누르고 처음 읽을 때 막힌 것도 같다.
#[test]
fn a_key_store_that_blocks_later_ends_the_popup() {
    let (mut rig, listed) = Rig::encrypted();
    rig.run_keys(&listed, KeyInput::Disable(Password::new(THEIRS)));
    assert_eq!(rig.told(), &KeyTold::Wrong);
    rig.refresh();
    rig.fail_the_read(ReadError::KeyStore(denied()));
    assert_eq!(rig.state().keys.step, KeyStep::Idle);

    let sent = rig.hub.count(KEYS);
    rig.begin_keys(&listed, change(NEXT));
    assert!(rig.state().keys.is_working());
    rig.fail_the_read(ReadError::KeyStore(denied()));
    assert_eq!(rig.state().keys.step, KeyStep::Idle);
    assert_eq!((rig.state().conflict, rig.hub.count(KEYS)), (None, sent));
}

/// 손상된 칸을 비우는 중에 키 저장소가 막히면 작업을 닫고 페이지가 까닭을 말한다. 비운 것이 확실한 칸은 목록이 온 뒤에 말한다.
#[test]
fn a_key_store_that_blocks_the_clearing_ends_the_work() {
    for cleared in [false, true] {
        let (mut rig, listed) = filled();
        let end = ChangeEnd::KeyStore {
            error: denied(),
            cleared,
        };
        rig.ends_with(&listed, end, false);
        assert_eq!(rig.state().keys.step, KeyStep::Idle);
        assert_eq!(rig.state().slots, SlotsState::KeyStore(denied()));
        assert_eq!(rig.state().conflict, None);
        if cleared {
            saves(&rig);
        }
        rig.read_again();
        let told = HubConflict {
            cleared,
            ..HubConflict::default()
        };
        assert_eq!(rig.state().conflict, cleared.then_some(told));
    }
}

/// 비웠는지 모르던 칸은, 키 저장소가 막혀 작업이 닫힌 뒤 목록에서 비워진 것이 보일 때만 충돌로 말한다. 따로 비웠다고 하지 않는다.
#[test]
fn a_slot_cleared_late_after_the_key_store_blocked_is_told_as_a_conflict() {
    for arrives in [false, true] {
        let mut rig = loses_the_cleaning(false);
        rig.hub.accept(OVERVIEW);
        rig.refresh();
        rig.fail_the_read(ReadError::KeyStore(denied()));
        assert_eq!(rig.state().keys.step, KeyStep::Idle);
        rig.events();
        if arrives {
            rig.hub.stored(|stored| stored.set(0, None));
        }
        rig.read_again();
        let told = HubConflict {
            cleared: true,
            ..HubConflict::default()
        };
        assert_eq!(rig.state().conflict, arrives.then_some(told));
        assert_eq!(rig.events(), []);
    }
}

/// 목록 전체를 거절하면 앞의 충돌은 보았든 아니든 사라지고, 다시 읽을 수 있게 되어도 되살아나지 않는다.
#[test]
fn a_refused_list_ends_what_was_told_before() {
    for seen in [false, true] {
        for pressed in [false, true] {
            let (mut rig, listed) = filled();
            rig.hub.stored(|stored| stored.other_sets_password(THEIRS));
            let now = rig.read_again();
            if pressed {
                rig.run_keys(&listed, enable(FIRST));
            } else {
                rig.ask(HubAsks {
                    keys_moved: Some(now),
                    ..HubAsks::default()
                });
            }
            assert!(rig.state().conflict.is_some());
            if seen {
                rig.saw();
            }
            let before = rig.hub.stored(|stored| stored.key_state.clone());
            refused(&mut rig);
            assert_eq!(rig.state().conflict, None, "{seen} {pressed}");
            rig.hub.stored(|stored| stored.key_state = before);
            rig.read_again();
            assert_eq!(rig.state().conflict, None, "{seen} {pressed}");
        }
    }
}
