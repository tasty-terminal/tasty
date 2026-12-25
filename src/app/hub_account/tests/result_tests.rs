//! 칸 비우기, 계정 기록 지우기, 볼 때까지 남는 결과.

use std::collections::BTreeSet;

use tasty_hub_account::{ClearEnd, Finished, ForgetAccountEnd, Reason, SlotShape};
use tasty_ui_widgets::{
    HubConflict, HubMoved, HubReason, HubResult, HubResultKind, HubResultSlot, ShareImportCause,
};

use super::fake::{OTHER_ACCOUNT, OVERVIEW};
use super::stored::{Stored, document};
use super::*;

const CLEAR_1: &str = "DELETE /api/v1/me/settings/slots/1";
const GET_1: &str = "GET /api/v1/me/settings/slots/1";
const NO_IDS: [u64; 0] = [];
const CLEAR_2: &str = "DELETE /api/v1/me/settings/slots/2";

/// 두 칸에 저장본이 있는 기기.
pub(super) fn filled() -> (Rig, Listed) {
    let mut rig = Rig::signed_in();
    rig.hub.stored(|stored| {
        stored.other_saves(0, &document("one", ""));
        stored.other_saves(1, &document("two", ""));
    });
    rig.listed();
    let listed = rig.read_again();
    // 앞 읽기에 딸린 답을 먼저 거둔다. 남으면 시험이 기다리는 답으로 잘못 센다.
    rig.record_told();
    rig.events();
    (rig, listed)
}

impl Rig {
    pub(super) fn read_again(&mut self) -> Listed {
        self.ask(HubAsks {
            refresh: true,
            ..HubAsks::default()
        });
        self.listed()
    }

    pub(crate) fn begin_clear(&mut self, listed: &Listed, n: u8) {
        self.ask(HubAsks {
            clear: Some((listed.clone(), n)),
            ..HubAsks::default()
        });
    }

    fn clear(&mut self, listed: &Listed, n: u8) {
        self.begin_clear(listed, n);
        self.until("the slot", |state| state.clearing.is_empty());
    }

    pub(super) fn saw_results(&mut self, ids: &[u64]) {
        self.ask(HubAsks {
            saw: Seen {
                results: ids.iter().copied().collect(),
                ..Seen::default()
            },
            ..HubAsks::default()
        });
    }

    fn saw_row(&mut self, listed: &Listed, n: u8) {
        self.ask(HubAsks {
            saw_rows: BTreeSet::from([(listed.number, n)]),
            ..HubAsks::default()
        });
    }

    pub(super) fn result_ids(&self) -> Vec<u64> {
        self.state().results.iter().map(|r| r.id).collect()
    }

    fn cleared_with(&mut self, end: ClearEnd) {
        let session = self.state().session;
        let end = Finished {
            end,
            read_again: false,
        };
        let clearing = self.clearing();
        self.answer(Answer::Cleared(session, clearing, end));
    }

    /// 마지막으로 읽은 목록을 보고 맡긴 1번 칸의 비우기.
    pub(super) fn clearing(&self) -> Clearing {
        Clearing {
            slot: SlotId::new(1).expect("a slot"),
            n: 1,
            shown: self.shown.expect("a list was read"),
        }
    }
}

fn not_confirmed() -> ClearEnd {
    ClearEnd::Failed {
        reason: Reason::Server,
        unsure: true,
        login_ended: false,
    }
}

fn failed(reason: Reason) -> ClearEnd {
    ClearEnd::Failed {
        reason,
        unsure: false,
        login_ended: false,
    }
}

/// 비운 칸은 다시 읽은 목록에서 비어 있다. 비우는 중인 칸은 또 비우지 않고, 다른 칸은 함께 비울 수 있다.
#[test]
fn a_slot_is_cleared_once_and_the_list_is_read_again() {
    let (mut rig, listed) = filled();
    let (held, release) = rig.hub.hold(CLEAR_1);
    rig.begin_clear(&listed, 1);
    held.recv_timeout(WAIT).expect("the request");
    rig.begin_clear(&listed, 1);
    rig.begin_clear(&listed, 2);
    rig.begin_clear(&listed, 3);
    assert_eq!(rig.state().clearing, [1, 2], "the third is empty");
    assert_eq!(rig.state().slots, SlotsState::Loaded(listed.clone()));
    drop(release);
    rig.until("the slots", |state| state.clearing.is_empty());
    let after = rig.listed();
    assert_ne!(after, listed);
    let slots = after.snapshot.slots().expect("usable");
    assert!(slots.iter().all(|s| matches!(s.shape, SlotShape::Empty)));
    assert_eq!((rig.hub.count(CLEAR_1), rig.hub.count(CLEAR_2)), (1, 1));
    assert_eq!(rig.events(), [HubEvent::Cleared(1), HubEvent::Cleared(2)]);
    assert_eq!(rig.state().results, []);
    assert_eq!(rig.state().conflict, None);
}

fn moved(unsure: bool) -> HubConflict {
    HubConflict {
        unsure,
        ..HubConflict::default()
    }
}

/// 확인한 뒤에 다른 기기가 저장했으면 그 저장본은 남는다. 알림은 본 뒤에 새로 읽을 때 사라진다.
#[test]
fn a_slot_that_changed_after_it_was_shown_is_not_cleared() {
    let (mut rig, listed) = filled();
    rig.hub
        .stored(|stored| stored.other_saves(0, &document("newer", "")));
    rig.clear(&listed, 1);
    let told = Some(moved(false));
    assert_eq!(rig.state().conflict, told);
    assert_eq!(rig.events(), [HubEvent::Conflict]);
    let after = rig.listed();
    let slots = after.snapshot.slots().expect("usable");
    let SlotShape::Open(document) = &slots[0].shape else {
        panic!("the slot was cleared");
    };
    assert_eq!(document.header().slot_name.as_deref(), Some("newer"));
    assert_eq!(rig.state().results, []);

    rig.read_again();
    assert_eq!(rig.state().conflict, told, "it was not seen");
    rig.saw();
    assert_eq!(rig.state().conflict, told);
    // 칸을 받는 것은 저장 칸을 바꾸지 않으므로 본 것도 남긴다.
    let now = rig.listed();
    rig.ask(HubAsks {
        get: Some((now, 1)),
        ..HubAsks::default()
    });
    assert_eq!(rig.state().getting, Some(1));
    assert_eq!(rig.state().conflict, told);
    rig.read_again();
    assert_eq!(rig.state().conflict, None);
}

#[test]
fn a_conflict_that_was_not_seen_keeps_what_it_did_not_know() {
    let (mut rig, _) = filled();
    let end_with = |rig: &mut Rig, end| {
        rig.cleared_with(end);
        rig.state().conflict.expect("a conflict").unsure
    };
    assert!(end_with(&mut rig, ClearEnd::ConflictUnsure));
    // 칸이 달라져 모르던 비우기는 더 될 수 없지만, 그 알림을 아직 보지 않았다.
    let newer = document("newer", "");
    rig.hub.stored(|stored| stored.other_saves(0, &newer));
    let listed = rig.read_again();
    assert!(end_with(&mut rig, ClearEnd::Conflict), "not seen");
    rig.saw();
    assert!(!end_with(&mut rig, ClearEnd::Conflict), "seen");
    // 칸을 다시 바꾸면 본 것은 사라진다.
    rig.saw();
    rig.clear(&listed, 1);
    assert_eq!(rig.state().conflict, None);
    rig.cleared_with(ClearEnd::Conflict);
    rig.service.window_closed();
    assert!(rig.state().conflict.is_some());
    rig.saw();
    rig.service.window_closed();
    assert_eq!(rig.state().conflict, None);
}

/// 비우지 못한 까닭은 볼 때까지 남고, 바뀐 것이 없음이 확실하면 다시 읽지 않는다.
#[test]
fn failed_clears_stay_until_they_are_seen() {
    let (mut rig, listed) = filled();
    let reads = rig.hub.count(OVERVIEW);
    rig.hub.refuse(CLEAR_1, 429, "{}");
    rig.clear(&listed, 1);
    let first = HubResult {
        id: 1,
        slot: Some(HubResultSlot { n: 1, name: None }),
        kind: HubResultKind::ClearUnsure(HubReason::Busy),
    };
    assert_eq!(rig.state().results, [first]);
    assert_eq!(rig.events(), [HubEvent::ClearFailed(HubReason::Busy)]);
    assert_eq!(rig.state().slots, SlotsState::Loaded(listed.clone()));
    assert_eq!(rig.hub.count(OVERVIEW), reads);

    rig.hub.refuse(CLEAR_2, 500, "{}");
    rig.clear(&listed, 2);
    assert_eq!(rig.result_ids(), [2, 1], "the newest comes first");
    let kind = HubResultKind::ClearUnsure(HubReason::Server);
    assert_eq!(rig.state().results[0].kind, kind);
    rig.listed();
    // 받기의 결과는 비우기를 시작해도 남는다.
    let slot = HubResultSlot { n: 3, name: None };
    let kind = HubResultKind::GetFailed(HubReason::Server);
    rig.service.add_result(Some(slot), kind);
    assert_eq!(rig.result_ids(), [2, 1, 3]);
    rig.saw_results(&[1, 3]);
    assert_eq!(rig.result_ids(), [2, 1, 3], "seen, not closed");
    rig.clear(&listed, 1);
    assert_eq!(rig.result_ids(), [4, 2, 3]);
    rig.ask(HubAsks {
        close_result: Some(4),
        ..HubAsks::default()
    });
    assert_eq!(rig.result_ids(), [2, 3]);
    rig.service.window_closed();
    assert_eq!(rig.result_ids(), [2]);
}

/// 답을 붙잡은 채 로그아웃하면 그 결과는 아무 데도 나오지 않는다. 로그아웃하지 않으면 한 번 나온다.
#[test]
fn a_clear_that_ends_after_signing_out_is_not_told() {
    for (signs_out, told) in [(true, 0), (false, 1)] {
        for refused in [true, false] {
            let (mut rig, listed) = filled();
            if refused {
                rig.hub.refuse(CLEAR_1, 429, "{}");
            }
            let (held, release) = rig.hub.hold(CLEAR_1);
            rig.begin_clear(&listed, 1);
            held.recv_timeout(WAIT).expect("the request");
            if signs_out {
                rig.sign_out();
                assert!(rig.state().clearing.is_empty());
            }
            let before = rig.wakes.load(Ordering::SeqCst);
            drop(release);
            rig.wait_for_wake(before);
            rig.service.poll(&rig.wake);
            rig.until("the clear", |state| state.clearing.is_empty());
            assert_eq!(rig.events().len(), told);
            assert_eq!(rig.state().results.len(), told * usize::from(refused));
            assert_eq!(rig.state().conflict, None);
        }
    }
}

/// 앞 로그인에서 맡긴 일의 답은 다음 로그인의 것이 되지 않는다.
#[test]
fn an_answer_of_the_last_login_is_not_told_in_the_next() {
    let (mut rig, _) = filled();
    let session = rig.state().session;
    rig.sign_out();
    rig.sign_in();
    let listed = rig.listed();
    rig.events();
    let late = || Finished {
        end: failed(Reason::Server),
        read_again: true,
    };
    rig.answer(Answer::Cleared(session, rig.clearing(), late()));
    let forgotten = ForgetAccountEnd::Forgotten {
        record: RecordWrite::Written,
        read: Ok(listed.snapshot.clone()),
    };
    rig.answer(Answer::AccountForgotten(session, 1, forgotten));
    assert_eq!((rig.events(), rig.result_ids()), (vec![], vec![]));
    assert_eq!(rig.state().slots, SlotsState::Loaded(listed));
    let session = rig.state().session;
    rig.answer(Answer::Cleared(session, rig.clearing(), late()));
    assert_eq!((rig.events().len(), rig.result_ids().len()), (1, 1));
    assert_eq!(rig.state().slots, SlotsState::Loading);
}

/// 만료돼도 결과를 보관했다가, 같은 계정으로 다시 로그인해 목록을 읽으면 보인다. 다른 계정으로 로그인하거나 로그아웃하면 버린다.
/// 이 컴퓨터에 적용한 가져오기의 결과는 남기고 칸은 말하지 않는다.
#[test]
fn results_of_the_slots_wait_for_the_same_account() {
    for way in ["same", "other", "sign out"] {
        let (mut rig, listed) = filled();
        let slot = || HubResultSlot {
            n: 1,
            name: Some("one".to_owned()),
        };
        let unapplied = HubResultKind::NotApplied(Vec::new());
        rig.service.add_result(Some(slot()), unapplied);
        rig.service
            .add_result(Some(slot()), HubResultKind::GetFailed(HubReason::Server));
        assert!(!rig.state().returning);
        if way == "sign out" {
            rig.sign_out();
        } else {
            rig.hub.refuse(CLEAR_1, 500, "{}");
            rig.hub.end_login();
            rig.clear(&listed, 1);
            assert_eq!(rig.state().login, LoginState::Expired { unsure: true });
            assert!(rig.state().returning);
            assert_eq!(rig.result_ids(), [3, 2, 1]);
            let named: Vec<_> = rig.state().results.iter().map(|r| &r.slot).collect();
            assert!(named[0].is_some() && named[1].is_some() && named[2].is_none());
            rig.hub.accept(TOKEN);
            rig.hub.accept(OVERVIEW);
        }
        if way == "other" {
            rig.hub.stored(|stored| {
                *stored = Stored::default();
                stored.account = Some(OTHER_ACCOUNT);
            });
        }
        let (held, release) = rig.hub.hold(OVERVIEW);
        rig.sign_in();
        held.recv_timeout(WAIT).expect("the request");
        assert_eq!(rig.state().returning, way == "same", "{way}");
        drop(release);
        rig.listed();
        assert!(!rig.state().returning);
        let kept: &[u64] = if way == "same" { &[3, 2, 1] } else { &[1] };
        assert_eq!(rig.result_ids(), kept, "{way}");
    }
}

/// 비우기가 되지 않았거나 모르는 채로 끝나면 어떻게 끝났든 알린다. 만료됐으면 까닭 대신 다시 로그인하라고 한다.
#[test]
fn a_clear_never_ends_without_a_word() {
    let expired = ClearEnd::Failed {
        reason: Reason::Server,
        unsure: true,
        login_ended: true,
    };
    let server = HubEvent::ClearFailed(HubReason::Server);
    for (end, event, results, unsure) in [
        (ClearEnd::Blocked, server.clone(), 1, true),
        (ClearEnd::Dropped, server.clone(), 1, true),
        (failed(Reason::Server), server, 1, false),
        (ClearEnd::LoginEnded, HubEvent::ClearExpired, 0, false),
        (expired, HubEvent::ClearExpired, 1, true),
    ] {
        let (mut rig, _) = filled();
        rig.cleared_with(end.clone());
        assert_eq!(rig.events(), [event], "{end:?}");
        assert_eq!(rig.state().results.len(), results, "{end:?}");
        if !matches!(rig.state().login, LoginState::Expired { .. }) {
            rig.cleared_with(ClearEnd::LoginEnded);
        }
        assert_eq!(rig.state().login, LoginState::Expired { unsure }, "{end:?}");
    }
    crate::i18n::init("en");
    let (words, _) = HubEvent::ClearExpired.toast(false).expect("a toast");
    let reason = crate::i18n::t("settings.hub.expired_unsure");
    let sentence = crate::i18n::t_fmt("settings.hub.clear_failed", reason);
    assert_eq!(words, sentence);
    assert_eq!(HubEvent::ClearExpired.toast(true), None);
}

/// 다른 요청이 만료를 먼저 알면 기다리던 비우기는 보내지 않은 것이다. 하나하나 알린다.
#[test]
fn clears_that_wait_when_the_login_ends_are_told() {
    let (mut rig, listed) = filled();
    let (held, release) = rig.hub.hold(OVERVIEW);
    rig.ask(HubAsks {
        refresh: true,
        ..HubAsks::default()
    });
    held.recv_timeout(WAIT).expect("the request");
    rig.begin_clear(&listed, 1);
    rig.begin_clear(&listed, 2);
    assert_eq!(rig.state().clearing, [1, 2]);
    rig.service.expire(&rig.wake.clone());
    drop(release);
    assert_eq!(
        rig.events(),
        [HubEvent::ClearExpired, HubEvent::ClearExpired]
    );
    assert_eq!(rig.state().login, LoginState::Expired { unsure: false });
}

/// 로그아웃하느라 버린 비우기는 알리지 않는다. 로그아웃하지 못했으면 그때 알린다.
#[test]
fn a_clear_dropped_by_a_sign_out_is_told_only_when_it_stopped() {
    for stops in [false, true] {
        let (mut rig, _) = filled();
        if stops {
            rig.store.state().delete_error = Some(denied());
        }
        rig.ask_sign_out();
        // 로그아웃의 답이 먼저 와 있을 수 있으므로 거두지 않고 이 답만 넣는다.
        let session = rig.state().session;
        let dropped = Finished {
            end: ClearEnd::Dropped,
            read_again: false,
        };
        let clearing = rig.clearing();
        rig.service
            .cleared(session, clearing, dropped, &rig.wake.clone());
        assert_eq!(rig.events(), []);
        rig.until("the sign out", |state| {
            state.sign_out != SignOutStep::Working
        });
        let told = rig
            .events()
            .contains(&HubEvent::ClearFailed(HubReason::Server));
        assert_eq!((told, rig.result_ids().len()), (stops, usize::from(stops)));
    }
    // 키부터 지우지 못해 바뀐 것이 없는 로그아웃도 같다.
    let (mut rig, _) = filled();
    rig.ask_sign_out();
    let (session, wake) = (rig.state().session, rig.wake.clone());
    let dropped = Finished {
        end: ClearEnd::Dropped,
        read_again: false,
    };
    let clearing = rig.clearing();
    rig.service.cleared(session, clearing, dropped, &wake);
    rig.service.signed_out(SignOutEnd::KeyKept(denied()), &wake);
    assert_eq!(rig.result_ids().len(), 1);
    let told = HubEvent::ClearFailed(HubReason::Server);
    assert_eq!(rig.events(), [told, HubEvent::SignOutFailed]);
}

/// 성공했어도 그 칸을 보기 전에 만료되면 저장 칸이 그대로라고 하지 않는다.
#[test]
fn a_clear_that_worked_is_remembered_until_its_row_was_seen() {
    for seen in [false, true] {
        let (mut rig, listed) = filled();
        rig.clear(&listed, 1);
        let after = rig.listed();
        if seen {
            rig.saw_row(&after, 1);
        }
        rig.cleared_with(ClearEnd::LoginEnded);
        assert_eq!(rig.state().login, LoginState::Expired { unsure: !seen });
    }
}

/// 거절된 뒤 스스로 다시 읽지 못하면 옛 목록을 최신인 것처럼 두지 않는다. 바뀐 것이 없는 실패와, 이미 읽는 중일 때는 그대로다.
#[test]
fn a_refused_clear_that_cannot_read_again_leaves_no_old_list() {
    let busy = SlotsState::Failed(Reason::Busy);
    for (end, hides) in [
        (ClearEnd::Conflict, true),
        (ClearEnd::ConflictUnsure, true),
        (ClearEnd::Blocked, true),
        (ClearEnd::NotSent, true),
        (failed(Reason::Busy), false),
    ] {
        let (mut rig, _) = filled();
        rig.cleared_with(end.clone());
        assert_eq!(rig.state().slots == busy, hides, "{end:?}");
        let (mut rig, _) = filled();
        rig.ask(HubAsks {
            refresh: true,
            ..HubAsks::default()
        });
        rig.cleared_with(end);
        assert_eq!(rig.state().slots, SlotsState::Loading);
        rig.listed();
    }
}

/// 이미 이 컴퓨터에 적용한 가져오기의 결과는 로그인이 바뀌어도 남지만 칸은 말하지 않는다.
#[test]
fn signing_out_drops_what_was_done_with_the_slots() {
    let (mut rig, _) = filled();
    let slot = || HubResultSlot {
        n: 1,
        name: Some("one".to_owned()),
    };
    let imported = HubResultKind::ImportFailed(ShareImportCause::Changed);
    for kind in [
        HubResultKind::GetFailed(HubReason::Server),
        imported.clone(),
        HubResultKind::GetMoved(HubMoved::Changed),
        HubResultKind::ClearUnsure(HubReason::Server),
    ] {
        rig.service.add_result(Some(slot()), kind);
    }
    rig.cleared_with(ClearEnd::Conflict);
    assert_eq!(rig.result_ids(), [4, 3, 2, 1]);
    rig.sign_out();
    let left = HubResult {
        id: 2,
        slot: None,
        kind: imported,
    };
    assert_eq!(rig.state().results, [left]);
    assert_eq!(rig.state().conflict, None);
}

/// 옛 상태를 준 계정의 기록을 지우면 지금 상태를 받아들인다.
#[test]
fn a_forgotten_account_takes_what_the_hub_has_now() {
    let (mut rig, _) = filled();
    let restored = rig.hub.stored(|stored| {
        let before = stored.slots[0].clone();
        stored.other_saves(0, &document("newer", ""));
        before
    });
    rig.read_again();
    rig.hub.stored(|stored| stored.slots[0] = restored);
    let older = rig.read_again();
    let shape = |listed: &Listed| listed.snapshot.slots().expect("usable")[0].shape.clone();
    assert!(matches!(shape(&older), SlotShape::Older));
    let forget = |listed: &Listed| HubAsks {
        forget_account: Some(listed.clone()),
        ..HubAsks::default()
    };
    rig.ask(forget(&older));
    assert_eq!(rig.state().slots, SlotsState::Loading);
    let after = rig.listed();
    assert!(matches!(shape(&after), SlotShape::Open(_)));
    assert_eq!(rig.events(), [HubEvent::Forgotten]);
    // 지울 까닭이 없는 계정에서는 하지 않는다.
    rig.ask(forget(&after));
    assert_eq!(rig.state().slots, SlotsState::Loaded(after));
}

/// 데이터 키를 지우지 못했으면 기록도 그대로다. 지웠다고 말하지 않는다.
#[test]
fn a_key_that_stays_is_a_failure_of_the_key_store() {
    let (mut rig, _) = filled();
    for (end, slots) in [
        (
            ForgetAccountEnd::KeyKept(denied()),
            SlotsState::KeyStore(denied()),
        ),
        (
            ForgetAccountEnd::Dropped,
            SlotsState::Failed(Reason::Server),
        ),
    ] {
        let (session, reads) = (rig.state().session, rig.service.reads);
        rig.answer(Answer::AccountForgotten(session, reads, end));
        assert_eq!(rig.state().slots, slots);
        assert_eq!(rig.events(), []);
    }
}

#[test]
fn results_and_conflicts_point_at_the_page_only_from_elsewhere() {
    use crate::adapters::ui::ToastKind;
    crate::i18n::init("en");
    let cleared = HubEvent::Cleared(2);
    for here in [true, false] {
        let (words, kind) = cleared.toast(here).expect("a toast");
        assert!(words.contains('2'));
        assert_eq!(kind, ToastKind::Success);
    }
    let busy = HubEvent::ClearFailed(HubReason::Busy);
    let (words, kind) = busy.toast(false).expect("a toast");
    assert_eq!(kind, ToastKind::Error);
    let reason = HubReason::Busy.words(crate::settings_ui::settings_share::outcome::copy());
    let sentence = crate::i18n::t_fmt("settings.hub.clear_failed", &reason);
    assert_eq!(words, sentence, "it says what failed without pointing");
    let (words, kind) = HubEvent::Conflict.toast(false).expect("a toast");
    assert_eq!(kind, ToastKind::Warning);
    assert!(words.contains(crate::i18n::t("settings.hub.l2")), "{words}");
    assert_eq!(
        (busy.toast(true), HubEvent::Conflict.toast(true)),
        (None, None)
    );
}

#[test]
fn seen_results_are_added_up() {
    let mut seen = Seen::default();
    for id in [1, 2] {
        seen.add(&Seen {
            results: BTreeSet::from([id]),
            ..Seen::default()
        });
    }
    assert_eq!(seen.results, BTreeSet::from([1, 2]));
}

/// 되었는지 모르는 비우기나 보지 않은 충돌이 있는 채로 로그인이 끝나면, 무엇이 만료를 알게 했든 모른다고 한다.
#[test]
fn what_was_not_confirmed_or_seen_is_remembered_when_the_login_ends() {
    let sure = failed(Reason::Server);
    for (end, saw, unsure) in [
        (not_confirmed(), true, true),
        (ClearEnd::ConflictUnsure, true, true),
        (sure, false, false),
        (ClearEnd::Conflict, true, false),
        (ClearEnd::Conflict, false, true),
    ] {
        for way in ["read", "get", "clear"] {
            let (mut rig, listed) = filled();
            rig.cleared_with(end.clone());
            if saw {
                rig.saw();
            }
            rig.hub.end_login();
            match way {
                "read" => {
                    rig.ask(HubAsks {
                        open: true,
                        ..HubAsks::default()
                    });
                }
                "get" => {
                    rig.hub.refuse(GET_1, 401, r#"{"code":"unauthorized"}"#);
                    rig.ask(HubAsks {
                        get: Some((listed, 1)),
                        ..HubAsks::default()
                    });
                }
                _ => rig.cleared_with(ClearEnd::LoginEnded),
            }
            rig.until("the expiry", |state| {
                matches!(state.login, LoginState::Expired { .. })
            });
            let expected = LoginState::Expired { unsure };
            assert_eq!(rig.state().login, expected, "{end:?} {saw} {way}");
            assert_eq!(rig.state().conflict.is_some(), !saw && unsure);
        }
    }
}

/// 목록을 읽은 것만으로는 되었는지 안 것이 아니다. 그 뒤의 목록에서 그 칸을 사용자가 보아야 한다.
#[test]
fn a_change_is_settled_by_seeing_its_row_in_a_later_list() {
    for (later, n, unsure) in [
        (None, 1, true),
        (Some(false), 1, true),
        (Some(true), 2, true),
        (Some(true), 1, false),
    ] {
        let (mut rig, before) = filled();
        rig.cleared_with(not_confirmed());
        let after = rig.read_again();
        if let Some(later) = later {
            let seen = if later { after } else { before };
            rig.saw_row(&seen, n);
        }
        rig.cleared_with(ClearEnd::LoginEnded);
        let expected = LoginState::Expired { unsure };
        assert_eq!(rig.state().login, expected, "{later:?} {n}");
    }
}

/// 만료돼도 같은 계정으로 다시 로그인하면 이어진다. 로그아웃하거나 다른 계정으로 로그인하면 버린다.
#[test]
fn what_is_held_belongs_to_the_account() {
    let told = Some(moved(true));
    for way in ["same", "other", "sign out"] {
        let (mut rig, _) = filled();
        rig.cleared_with(ClearEnd::ConflictUnsure);
        if way == "sign out" {
            rig.sign_out();
            assert_eq!(rig.state().conflict, None);
        } else {
            rig.cleared_with(ClearEnd::LoginEnded);
            assert_eq!(rig.state().conflict, told);
        }
        if way == "other" {
            rig.hub.stored(|stored| {
                *stored = Stored::default();
                stored.account = Some(OTHER_ACCOUNT);
            });
        }
        rig.sign_in();
        let listed = rig.listed();
        let kept = way == "same";
        assert_eq!(rig.state().conflict, told.filter(|_| kept), "{way}");
        // 충돌을 보았어도 그 칸을 보지 않았으면 여전히 모른다.
        rig.saw();
        rig.cleared_with(ClearEnd::LoginEnded);
        let expected = LoginState::Expired { unsure: kept };
        assert_eq!(rig.state().login, expected, "{way}");
        assert_eq!(rig.state().conflict, None, "{way}");

        rig.sign_in();
        rig.listed();
        rig.saw_row(&listed, 1);
        rig.cleared_with(ClearEnd::LoginEnded);
        assert_eq!(rig.state().login, LoginState::Expired { unsure: false });
    }
}

/// 보내지 않은 비우기는 다시 읽은 목록으로 알릴 말을 정한다. 읽지 못했으면 그사이 달라진 것으로 두었다가 목록이 오면 다시 정하고,
/// 토스트가 될 일은 한 번만 낸다. 어느 것도 스스로 다시 보내지 않는다.
#[test]
fn a_clear_that_was_not_sent_is_told_by_the_list_read_after_it() {
    let not_sent = |unsure| HubEvent::ClearNotSent { unsure };
    let told = Some(moved(false));
    let sent = |unsure| Some(HubResultKind::ClearNotSent { unsure });
    let cases = [
        ("same", not_sent(false), sent(false), None),
        ("unsure", not_sent(true), sent(true), None),
        ("other slot", not_sent(false), sent(false), None),
        ("changed", HubEvent::Conflict, None, told),
        ("emptied", HubEvent::Conflict, None, told),
        ("blocked", not_sent(true), None, None),
    ];
    // Hub가 거절했으면 목록이 와도 까닭을 모른다.
    let server = HubEvent::ClearFailed(HubReason::Server);
    let failed = Some(HubResultKind::ClearUnsure(HubReason::Server));
    let refused = cases.clone().map(|(way, event, kind, conflict)| {
        if conflict.is_some() {
            (way, event, kind, conflict)
        } else {
            (way, server.clone(), failed.clone(), conflict)
        }
    });
    let unreachable = ClearEnd::Refused {
        reason: Reason::Unreachable,
        login_ended: false,
    };
    for (unread, end, cases) in [
        (false, ClearEnd::NotSent, cases.clone()),
        (true, ClearEnd::NotSent, cases),
        (false, unreachable.clone(), refused.clone()),
        (true, unreachable, refused),
    ] {
        for (way, event, kind, conflict) in cases {
            let (mut rig, _) = filled();
            if way == "unsure" {
                rig.cleared_with(not_confirmed());
                let first = rig.result_ids();
                rig.saw_results(&first);
                rig.service.close_result(first[0]);
                rig.events();
            }
            rig.hub.stored(|stored| match way {
                "changed" => stored.other_saves(0, &document("newer", "")),
                "other slot" => stored.other_saves(1, &document("newer", "")),
                "emptied" => stored.set(0, None),
                "blocked" => *stored = Stored::default(),
                _ => {}
            });
            if unread {
                rig.cleared_with(end.clone());
                let why = match end {
                    ClearEnd::Refused { reason, .. } => reason,
                    _ => Reason::Busy,
                };
                assert_eq!(rig.state().slots, SlotsState::Failed(why));
                let unsure = way == "unsure";
                assert_eq!(rig.state().conflict, Some(moved(unsure)), "{way}");
                assert_eq!(rig.events(), [HubEvent::Conflict]);
                // 알림이 시키는 대로 새로 읽는다.
                rig.saw();
                rig.read_again();
                assert_eq!(rig.events(), [], "{way}");
            } else {
                let session = rig.state().session;
                let end = Finished {
                    end: end.clone(),
                    read_again: true,
                };
                rig.answer(Answer::Cleared(session, rig.clearing(), end));
                assert_eq!((rig.events(), rig.state().conflict), (vec![], None));
                rig.listed();
                assert_eq!(rig.events(), [event], "{way}");
            }
            let results = rig.state().results.iter();
            let kinds: Vec<_> = results.map(|result| result.kind.clone()).collect();
            assert_eq!(kinds, Vec::from_iter(kind), "{way} {unread}");
            assert_eq!(rig.state().conflict, conflict, "{way} {unread}");
            assert_eq!(rig.hub.count(CLEAR_1), 0, "{way}");
        }
    }
}

/// 응답을 잃지 않고 거절된 뒤 읽지 못하면 비웠는지 모른다고 하지 않는다. 응답을 잃었으면 모르는 것이다. 만료됐으면 알림은
/// 다시 로그인할 때까지 두고 토스트는 충돌이다.
#[test]
fn a_refused_clear_that_cannot_be_read_again_is_a_conflict() {
    for (lost, expires) in [(false, false), (false, true), (true, false)] {
        let (mut rig, listed) = filled();
        rig.hub
            .stored(|stored| stored.other_saves(0, &document("newer", "")));
        if lost {
            rig.hub.cut(CLEAR_1, false);
        }
        if expires {
            rig.hub.end_login();
        } else {
            rig.hub.refuse(OVERVIEW, 503, "{}");
        }
        rig.clear(&listed, 1);
        rig.until("the slots", |state| state.slots != SlotsState::Loading);
        if lost {
            assert_eq!(rig.events(), [HubEvent::ClearFailed(HubReason::Server)]);
            assert_eq!(rig.state().conflict, None);
            continue;
        }
        assert_eq!(rig.events(), [HubEvent::Conflict]);
        assert_eq!(rig.state().results, []);
        assert_eq!(rig.state().conflict, Some(moved(false)));
        if expires {
            assert_eq!(rig.state().login, LoginState::Expired { unsure: true });
        } else {
            assert_eq!(rig.state().slots, SlotsState::Failed(Reason::Server));
        }
    }
}

/// 되었는지 모르던 비우기가 뒤늦게 된 것으로 읽히면 그 알림을 지우고 된 것으로 한 번 알린다. 그 때문에 거절된 다음 비우기는
/// 따로 말하지 않는다.
#[test]
fn a_clear_that_worked_late_is_told_as_done() {
    for (again, unread) in [(None, false), (Some(false), false), (Some(true), true)] {
        let (mut rig, _) = filled();
        rig.cleared_with(not_confirmed());
        assert_eq!(rig.events(), [HubEvent::ClearFailed(HubReason::Server)]);
        rig.read_again();
        assert_eq!(rig.result_ids().len(), 1, "it can still be applied");
        if let Some(refused) = again {
            let end = if refused {
                ClearEnd::Refused {
                    reason: Reason::Server,
                    login_ended: false,
                }
            } else {
                ClearEnd::Conflict
            };
            rig.cleared_with(end);
            // 읽지 못한 동안에는 앞의 것이 되었는지도 모른다.
            let unsure = moved(true);
            assert_eq!(rig.state().conflict, Some(unsure));
            assert_eq!(rig.events(), [HubEvent::Conflict], "{unread}");
        }
        rig.hub.stored(|stored| stored.set(0, None));
        rig.read_again();
        assert_eq!(rig.events(), [HubEvent::Cleared(1)]);
        assert_eq!((rig.state().conflict, rig.result_ids()), (None, vec![]));
        rig.read_again();
        assert_eq!(rig.events(), []);
    }
}

/// 비우기의 답을 잃고 바로 읽은 칸이 그대로여도 요청은 늦게 적용될 수 있다. 뒤에 빈 칸을 보면 된 것으로 알린다. 보낸 것이
/// 거절돼 되지 않은 것이 확실하면, 뒤에 빈 칸은 다른 기기가 비운 것이다.
#[test]
fn a_clear_whose_answer_was_lost_can_still_work_after_the_slot_was_read() {
    for lost in [true, false] {
        let (mut rig, listed) = filled();
        if lost {
            rig.hub.cut(CLEAR_1, false);
            rig.hub.cut(CLEAR_1, false);
        } else {
            rig.hub.refuse(CLEAR_1, 400, "{}");
        }
        rig.clear(&listed, 1);
        let same = rig.listed();
        assert_eq!(rig.hub.count(CLEAR_1), if lost { 2 } else { 1 });
        let events = rig.events();
        assert!(matches!(events[..], [HubEvent::ClearFailed(_)]));
        let told = rig.result_ids();
        assert_eq!(told.len(), 1);
        rig.saw_row(&same, 1);
        rig.read_again();
        assert_eq!((rig.events(), rig.result_ids()), (vec![], told.clone()));

        rig.hub.stored(|stored| stored.set(0, None));
        rig.read_again();
        if lost {
            assert_eq!(rig.events(), [HubEvent::Cleared(1)]);
            assert_eq!(rig.result_ids(), NO_IDS);
        } else {
            assert_eq!((rig.events(), rig.result_ids()), (vec![], told));
        }
        rig.read_again();
        assert_eq!(rig.events(), []);
    }
}

/// 다시 읽어 달라졌어도 앞의 변경이 되었는지 확인하지 못했으면 충돌은 모른다고 한다. 그 뒤로 그 변경은 더 될 수 없다.
#[test]
fn a_conflict_after_a_change_that_is_not_known_does_not_deny_it() {
    let (mut rig, listed) = filled();
    rig.cleared_with(not_confirmed());
    rig.hub.stored(|stored| {
        stored.other_saves(0, &document("newer", ""));
        stored.other_saves(1, &document("newer", ""));
    });
    rig.clear(&listed, 2);
    assert_eq!(rig.state().conflict, Some(moved(true)));
    let after = rig.listed();
    rig.saw();
    rig.hub
        .stored(|stored| stored.other_saves(1, &document("newest", "")));
    rig.clear(&after, 2);
    assert_eq!(rig.state().conflict, Some(moved(false)));
}

/// 짐작으로 둔 충돌은 창을 닫아 지웠거나 만료된 뒤에도 규칙대로다. 지운 것은 되살리지 않고, 만료 뒤에는 이어진다.
#[test]
fn a_guessed_conflict_ends_with_its_notice_and_goes_on_after_an_expiry() {
    let (mut rig, _) = filled();
    rig.cleared_with(ClearEnd::NotSent);
    rig.saw();
    rig.service.window_closed();
    assert_eq!(rig.state().conflict, None);
    rig.read_again();
    assert_eq!(rig.state().results, []);

    rig.cleared_with(ClearEnd::NotSent);
    rig.events();
    rig.cleared_with(ClearEnd::LoginEnded);
    assert_eq!(rig.state().login, LoginState::Expired { unsure: true });
    rig.sign_in();
    rig.listed();
    let kind = HubResultKind::ClearNotSent { unsure: false };
    let results = rig.state().results.iter();
    assert_eq!(results.map(|r| r.kind.clone()).collect::<Vec<_>>(), [kind]);
    assert_eq!(rig.state().conflict, None);
}
