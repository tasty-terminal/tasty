//! 저장 칸 받기와, 받은 칸에서 가져온 결과.

use serde_json::json;
use tasty_account_hub::SlotId;
use tasty_ui_widgets::{
    HubMoved, HubReason, HubResult, HubResultKind, HubResultSlot, ShareImportCause,
};

use super::fake::OVERVIEW;
use super::result_tests::filled;
use super::stored::{Stored, document};
use super::*;

const GET_1: &str = "GET /api/v1/me/settings/slots/1";
const GET_2: &str = "GET /api/v1/me/settings/slots/2";

impl Rig {
    fn begin_get(&mut self, listed: &Listed, n: u8) {
        self.ask(HubAsks {
            get: Some((listed.clone(), n)),
            ..HubAsks::default()
        });
        assert_eq!(self.state().getting, Some(n));
    }

    fn got(&mut self) {
        self.until("the slot", |state| state.getting.is_none());
    }

    fn leave_get(&mut self) {
        self.ask(HubAsks {
            leave_get: true,
            ..HubAsks::default()
        });
        assert_eq!(self.state().getting, None);
    }
}

fn origin(rig: &Rig) -> SlotOrigin {
    SlotOrigin {
        session: rig.state().session,
        dropped: rig.state().dropped,
        slot: HubResultSlot {
            n: 1,
            name: Some("one".to_owned()),
        },
    }
}

fn slot_1() -> SlotId {
    SlotId::new(1).expect("a slot")
}

/// 기다리는 중인 첫 칸의 받기.
fn getting(rig: &Rig, listed: &Listed, origin: SlotOrigin) -> Getting {
    Getting {
        number: rig.service.gets,
        origin,
        slot: slot_1(),
        shown: listed.snapshot.mark(),
    }
}

/// 여러 칸을 누르면 마지막 칸만 연다. 문서의 내용은 `Debug`에 나오지 않는다.
#[test]
fn only_the_last_pressed_slot_is_opened() {
    let (mut rig, _) = filled();
    let text = document("two", "# MARK-51\n");
    rig.hub.stored(|stored| stored.other_saves(1, &text));
    let listed = rig.read_again();
    let (held, release) = rig.hub.hold(GET_1);
    rig.begin_get(&listed, 1);
    held.recv_timeout(WAIT).expect("the request");
    let (held_2, release_2) = rig.hub.hold(GET_2);
    rig.begin_get(&listed, 2);
    drop(release);
    // 일은 차례로 돌므로 둘째 요청이 나갔으면 첫 답은 이미 와 있다.
    held_2.recv_timeout(WAIT).expect("the second request");
    rig.service.poll(&rig.wake);
    assert_eq!(rig.state().getting, Some(2));
    assert!(rig.document().is_none(), "the first slot is dropped");
    drop(release_2);
    rig.got();
    let got = rig.document().expect("a document");
    let expected = SlotOrigin {
        session: rig.state().session,
        dropped: rig.state().dropped,
        slot: HubResultSlot {
            n: 2,
            name: Some("two".to_owned()),
        },
    };
    assert_eq!(got.origin, expected);
    assert!(got.document.as_str().contains("MARK-51"));
    let shown = format!("{got:?}");
    assert!(
        shown.contains("SlotDocument") && !shown.contains("MARK-51"),
        "{shown}"
    );
    assert!(rig.document().is_none(), "it is given once");
    assert_eq!((rig.events(), rig.result_ids()), (vec![], vec![]));
    // 빈 칸은 받지 않는다.
    rig.ask(HubAsks {
        get: Some((listed, 3)),
        ..HubAsks::default()
    });
    assert_eq!(rig.state().getting, None);
}

/// 받는 중에 페이지를 떠나면 온 문서는 버린다. 받지 못한 까닭은 그래도 알린다.
#[test]
fn a_slot_that_arrives_after_leaving_is_dropped_but_a_failure_is_told() {
    for (refused, closed) in [(false, false), (true, false), (false, true), (true, true)] {
        let (mut rig, listed) = filled();
        if refused {
            rig.hub.refuse(GET_1, 500, "{}");
        }
        let (held, release) = rig.hub.hold(GET_1);
        rig.begin_get(&listed, 1);
        held.recv_timeout(WAIT).expect("the request");
        if closed {
            rig.service.window_closed();
            assert_eq!(rig.state().getting, None);
        } else {
            rig.leave_get();
        }
        let before = rig.wakes.load(Ordering::SeqCst);
        drop(release);
        rig.wait_for_wake(before);
        rig.service.poll(&rig.wake);
        assert!(rig.document().is_none());
        if !refused {
            assert_eq!((rig.events(), rig.result_ids()), (vec![], vec![]));
            continue;
        }
        rig.until("the failure", |state| !state.results.is_empty());
        assert_eq!(rig.events(), [HubEvent::GetFailed]);
        let told = HubResult {
            id: 1,
            slot: Some(origin(&rig).slot),
            kind: HubResultKind::GetFailed(HubReason::Server),
        };
        assert_eq!(rig.state().results, [told]);
    }
}

/// 새로 받기를 시작하면 본 실패만 지운다.
#[test]
fn getting_again_drops_the_failure_that_was_seen() {
    let (mut rig, listed) = filled();
    rig.hub.refuse(GET_1, 500, "{}");
    for (saw, left) in [
        (vec![], vec![1]),
        (vec![], vec![2, 1]),
        (vec![2], vec![3, 1]),
    ] {
        rig.saw_results(&saw);
        rig.begin_get(&listed, 1);
        rig.got();
        assert_eq!(rig.result_ids(), left);
    }
    rig.saw_results(&[1]);
    rig.ask(HubAsks {
        importing: true,
        ..HubAsks::default()
    });
    assert_eq!(rig.result_ids(), [3]);
}

/// 보던 칸이 그사이 바뀌었으면 받지 않고 지금 목록을 보이며, 무엇이 바뀌었는지 누를 때의 이름으로 알린다.
#[test]
fn a_slot_that_moved_brings_the_new_list_and_says_what_changed() {
    let keys = |stored: &mut Stored, bytes: Option<&[u8]>| {
        stored.key_state = Some(json!({ "v": 1, "mode": "plain", "key_epoch": 2 }));
        match bytes {
            Some(bytes) => stored.other_saves(0, bytes),
            None => stored.set(0, None),
        }
    };
    let next = b"[tasty_export]\nformat = \"tasty-settings\"\nversion = 99\n";
    let newer = document("newer", "");
    type Change<'a> = &'a dyn Fn(&mut Stored);
    let cases: [(Change<'_>, Option<HubMoved>); 7] = [
        (
            &|stored| stored.other_saves(0, &newer),
            Some(HubMoved::Changed),
        ),
        (&|stored| stored.set(0, None), Some(HubMoved::Emptied)),
        (
            &|stored| stored.other_saves(0, next),
            Some(HubMoved::Changed),
        ),
        (
            &|stored| stored.set(0, Some(b"XXXX".to_vec())),
            Some(HubMoved::Changed),
        ),
        (
            &|stored| keys(stored, Some(&newer)),
            Some(HubMoved::Keys { emptied: false }),
        ),
        (
            &|stored| keys(stored, None),
            Some(HubMoved::Keys { emptied: true }),
        ),
        // 막힌 화면이 까닭을 말한다.
        (&|stored| *stored = Stored::default(), None),
    ];
    for (change, moved) in cases {
        let (mut rig, listed) = filled();
        rig.hub.stored(change);
        rig.begin_get(&listed, 1);
        rig.got();
        assert!(rig.document().is_none());
        assert_ne!(rig.listed(), listed);
        let told = moved.map(|moved| HubResult {
            id: 1,
            slot: Some(origin(&rig).slot),
            kind: HubResultKind::GetMoved(moved),
        });
        assert_eq!(rig.state().results, Vec::from_iter(told), "{moved:?}");
        assert_eq!(rig.events(), [], "{moved:?}");
        let now = rig.listed();
        if moved == Some(HubMoved::Changed) && now.snapshot.to_fetch(slot_1()).is_some() {
            rig.saw_results(&[1]);
            rig.begin_get(&now, 1);
            rig.got();
            let got = rig.document().expect("a document");
            assert_eq!(got.origin.slot.name.as_deref(), Some("newer"));
            assert!(rig.result_ids().is_empty(), "getting again drops it");
        }
    }
}

/// 이전 상태가 된 칸은 그 행이 말한다. 달라진 것이 없는데 받지 못했으면 Hub의 답이 맞지 않는 것이다.
#[test]
fn what_a_slot_that_moved_says_when_its_content_is_not_newer() {
    let (mut rig, _) = filled();
    rig.hub
        .stored(|stored| stored.other_saves(0, &document("one", "")));
    let listed = rig.read_again();
    rig.hub.stored(|stored| stored.slots[0].generation -= 1);
    rig.begin_get(&listed, 1);
    rig.got();
    assert!(rig.result_ids().is_empty());

    let (mut rig, listed) = filled();
    let same = FetchEnd::Moved(listed.snapshot.clone());
    let getting = getting(&rig, &listed, origin(&rig));
    rig.answer(Answer::Got(getting, same));
    let kinds: Vec<_> = rig.state().results.iter().map(|r| &r.kind).collect();
    assert_eq!(kinds, [&HubResultKind::GetFailed(HubReason::Server)]);

    // 세대는 그대로인데 내용이 열리지 않는다.
    let (mut rig, listed) = filled();
    rig.hub.stored(|stored| {
        let bytes = stored.slots[0].payload.as_mut().expect("full");
        bytes.truncate(8);
    });
    rig.begin_get(&listed, 1);
    rig.got();
    let kinds: Vec<_> = rig.state().results.iter().map(|r| &r.kind).collect();
    assert_eq!(kinds, [&HubResultKind::GetMoved(HubMoved::Same)]);
}

/// 그만둔 받기는 말하지 않는다. 목록을 새로 읽는 중이어도 기다리던 받기는 말한다.
#[test]
fn only_a_slot_that_is_awaited_says_that_it_moved() {
    for (then, told) in [("leave", false), ("get another", false), ("refresh", true)] {
        let (mut rig, listed) = filled();
        rig.hub
            .stored(|stored| stored.other_saves(0, &document("newer", "")));
        let (held, release) = rig.hub.hold(GET_1);
        rig.begin_get(&listed, 1);
        held.recv_timeout(WAIT).expect("the request");
        match then {
            "leave" => rig.leave_get(),
            "get another" => rig.begin_get(&listed, 2),
            _ => {
                rig.ask(HubAsks {
                    refresh: true,
                    ..HubAsks::default()
                });
                assert_eq!(rig.state().slots, SlotsState::Loading);
            }
        }
        drop(release);
        rig.got();
        rig.until("the new list", |state| match &state.slots {
            SlotsState::Loaded(now) => *now != listed,
            _ => false,
        });
        assert_eq!(rig.result_ids().len(), usize::from(told), "{then}");
    }
}

/// 새로 읽는 중이면 받다가 읽은 목록보다 그 목록이 더 새것이다. 앞의 것을 보였다가 바꾸지 않는다.
#[test]
fn a_list_that_came_with_a_slot_does_not_replace_one_that_is_being_read() {
    let (mut rig, listed) = filled();
    rig.hub
        .stored(|stored| stored.other_saves(0, &document("newer", "")));
    let now = rig.read_again();
    let (held, release) = rig.hub.hold(OVERVIEW);
    rig.ask(HubAsks {
        refresh: true,
        ..HubAsks::default()
    });
    held.recv_timeout(WAIT).expect("the request");
    let getting = getting(&rig, &listed, origin(&rig));
    rig.answer(Answer::Got(getting, FetchEnd::Moved(now.snapshot)));
    assert_eq!(rig.state().slots, SlotsState::Loading);
    assert_eq!(rig.result_ids().len(), 1);
    drop(release);
    assert!(rig.listed().number > now.number);
}

#[test]
fn a_login_that_ends_while_a_slot_is_read_is_expired() {
    let (mut rig, listed) = filled();
    rig.hub.refuse(GET_1, 401, r#"{"code":"unauthorized"}"#);
    rig.hub.end_login();
    rig.begin_get(&listed, 1);
    rig.got();
    assert_eq!(rig.state().login, LoginState::Expired { unsure: false });
    assert!(rig.document().is_none() && rig.result_ids().is_empty());
}

/// 로그아웃한 뒤에 온 문서는 앞 로그인의 것이라 버린다.
#[test]
fn a_slot_of_the_last_login_is_not_opened() {
    let (mut rig, listed) = filled();
    let last = rig.state().dropped;
    rig.begin_get(&listed, 1);
    rig.got();
    let got = rig.document().expect("a document");
    rig.sign_out();
    rig.sign_in();
    rig.listed();
    let end = |document: &SlotDocument| FetchEnd::Fetched(document.document.clone());
    for (dropped, opened) in [(last, false), (rig.state().dropped, true)] {
        let mut origin = got.origin.clone();
        origin.dropped = dropped;
        let getting = getting(&rig, &listed, origin);
        rig.answer(Answer::Got(getting, end(&got)));
        assert_eq!(rig.document().is_some(), opened);
    }
}

/// 가져오기의 결과는 로그인이 바뀐 뒤에도 끝까지 알리지만, 그때는 어느 칸인지 말하지 않는다.
#[test]
fn an_import_names_the_slot_only_in_the_same_login() {
    let (mut rig, _) = filled();
    let origin = origin(&rig);
    let imported = |kind: HubResultKind| HubAsks {
        imported: vec![(origin.clone(), kind)],
        ..HubAsks::default()
    };
    let failed = HubResultKind::ImportFailed(ShareImportCause::Changed);
    let kept = HubResultKind::NotApplied(vec!["Folders".to_owned()]);
    rig.ask(imported(failed));
    assert_eq!(rig.events(), [HubEvent::ImportFailed]);
    assert_eq!(rig.state().results[0].slot, Some(origin.slot.clone()));
    rig.sign_out();
    rig.events();
    rig.ask(imported(kept));
    assert_eq!(rig.events(), [HubEvent::NotApplied]);
    let slots: Vec<_> = rig.state().results.iter().map(|r| &r.slot).collect();
    assert_eq!(slots, [&None, &None]);
}

/// 로그아웃이 데이터 키만 지우고 멈췄으면 받던 칸도 받은 칸도 버린다. 이미 맡긴 가져오기는 같은 로그인의 칸 이름으로 알린다.
#[test]
fn a_sign_out_that_deleted_only_the_key_drops_the_received_slot() {
    let (mut rig, listed) = filled();
    let origin = origin(&rig);
    let (held, release) = rig.hub.hold(GET_1);
    rig.begin_get(&listed, 1);
    held.recv_timeout(WAIT).expect("the request");
    rig.stop_the_sign_out();
    assert_eq!(rig.state().getting, None);
    assert_ne!(rig.state().dropped, origin.dropped);
    drop(release);
    rig.listed();
    assert!(rig.document().is_none());

    let listed = rig.read_again();
    rig.begin_get(&listed, 1);
    rig.got();
    let document = rig.document().expect("a document");
    rig.service.document = Some(document);
    rig.stop_the_sign_out();
    assert!(rig.document().is_none(), "it did not reach the window");
    rig.listed();
    rig.ask(HubAsks {
        imported: vec![(origin.clone(), HubResultKind::NotApplied(Vec::new()))],
        ..HubAsks::default()
    });
    assert_eq!(rig.state().results[0].slot, Some(origin.slot));
}

/// 받다가 새 목록을 받으면 그 목록과 함께 읽은 계정의 이름을 보인다.
#[test]
fn a_new_list_brings_the_name_of_the_account() {
    let (mut rig, listed) = filled();
    let newer = document("newer", "");
    rig.hub.stored(|stored| {
        stored.name = Some("NAME-NEW-31");
        stored.other_saves(0, &newer);
    });
    rig.begin_get(&listed, 1);
    rig.got();
    let profile = rig.state().profile.as_ref().expect("a profile");
    assert_eq!(profile.display_name.as_deref(), Some("NAME-NEW-31"));
}

/// 창과 앱이 주고받는 값에 담긴 이름은 로그에 남길 수 있는 글에 나오지 않는다.
#[test]
fn names_in_asks_and_states_stay_out_of_debug() {
    const DEVICE: &str = "NAME-DEVICE-41";
    const SLOT: &str = "NAME-SLOT-43";
    let (mut rig, _) = filled();
    let text = document(SLOT, "");
    rig.hub.stored(|stored| stored.other_saves(0, &text));
    let listed = rig.read_again();
    rig.begin_get(&listed, 1);
    rig.got();
    let received = rig.document().expect("a document");
    assert_eq!(received.origin.slot.name.as_deref(), Some(SLOT));
    let kind = HubResultKind::ImportFailed(ShareImportCause::Changed);
    let asks = || HubAsks {
        get: Some((listed.clone(), 1)),
        clear: Some((listed.clone(), 1)),
        forget_account: Some(listed.clone()),
        imported: vec![(received.origin.clone(), kind.clone())],
        device_name: Some(DEVICE.to_owned().into()),
        ..HubAsks::default()
    };
    let asked = format!("{:?}", asks());
    rig.ask(HubAsks {
        clear: None,
        forget_account: None,
        ..asks()
    });
    rig.until("the name", |state| &*state.device_name == DEVICE);
    assert_eq!(
        rig.state().results[0]
            .slot
            .as_ref()
            .expect("a slot")
            .name
            .as_deref(),
        Some(SLOT)
    );
    for (text, harmless) in [
        (asked, "ImportFailed"),
        (format!("{:?}", rig.state()), "ImportFailed"),
        (format!("{received:?}"), "SlotDocument"),
    ] {
        assert!(text.contains(harmless), "{text}");
        assert!(!text.contains(DEVICE) && !text.contains(SLOT), "{text}");
    }
}

/// 목록을 읽었으면 그 일이 어떻게 끝났든 새 표시 이름과 로그인 서비스를 보인다. 목록을 읽지 못했으면 앞의 것을 둔다.
#[test]
fn every_list_that_was_read_brings_the_account_line() {
    const RENAMED: &str = "Renamed";
    let names = |rig: &Rig| {
        let profile = rig.state().profile.clone().expect("a profile");
        let service = format!("{:?}", profile.login_provider);
        (profile.display_name.expect("a name"), service)
    };
    for end in [
        "get: a slot failed",
        "get: the slot moved",
        "get: left",
        "clear: not known",
        "read: a slot failed",
        "get: no list",
        "read: no list",
    ] {
        let (mut rig, listed) = filled();
        let before = names(&rig);
        rig.hub.stored(|stored| {
            stored.name = Some(RENAMED);
            stored.provider = Some("google");
            if end.starts_with("get") {
                stored.other_saves(0, &document("newer", ""));
            }
        });
        match end {
            "get: a slot failed" | "read: a slot failed" => rig.hub.refuse(GET_2, 500, "{}"),
            "get: no list" | "read: no list" => rig.hub.refuse(OVERVIEW, 500, "{}"),
            "clear: not known" => {
                rig.hub
                    .refuse("DELETE /api/v1/me/settings/slots/1", 500, "{}");
            }
            _ => {}
        }
        if end.starts_with("clear") {
            rig.begin_clear(&listed, 1);
            rig.until("the clear", |state| state.clearing.is_empty());
        } else if end.starts_with("read") {
            rig.ask(HubAsks {
                refresh: true,
                ..HubAsks::default()
            });
            rig.until("the list", |state| state.slots != SlotsState::Loading);
        } else {
            let (held, release) = rig.hub.hold(GET_1);
            rig.begin_get(&listed, 1);
            held.recv_timeout(WAIT).expect("the request");
            if end == "get: left" {
                rig.leave_get();
                drop(release);
                rig.until("the name", |state| {
                    let profile = state.profile.as_ref().expect("a profile");
                    profile.display_name.as_deref() == Some(RENAMED)
                });
            } else {
                drop(release);
                rig.got();
            }
        }
        let now = names(&rig);
        if end.ends_with("no list") {
            assert_eq!(now, before, "{end}");
        } else {
            assert_eq!(now.0, RENAMED, "{end}");
            assert_ne!(now.1, before.1, "{end}");
        }
    }
}
