//! 공유 암호의 작업과 그 끝, 새 복구 키, 되었는지 모르는 변경.

use tasty_hub_account::{
    ChangeEnd, Finished, KeyTask, NewPassword, OwnClears, Password, Reason, Sharing, SlotShape,
    Tried,
};
use tasty_ui_widgets::{HubConflict, HubHeldKey, HubReason};

use serde_json::json;

use super::super::attempts::Attempt;
use super::super::held::Change;
use super::super::key_state::{KeysState, UnsureChange};
use super::fake::{OTHER_ACCOUNT, OVERVIEW, TOKEN};
use super::result_tests::filled;
use super::stored::document;
use super::*;

pub(crate) const KEYS: &str = "PUT /api/v1/me/settings/key-state";
const CLEAR_1: &str = "DELETE /api/v1/me/settings/slots/1";
/// 눈에 띄는 암호.
pub(crate) const FIRST: &str = "PASS-first-77";
pub(super) const NEXT: &str = "PASS-next-77";
pub(super) const THEIRS: &str = "PASS-theirs-77";
const DISMISS: &str = "";

pub(crate) fn new(password: &str) -> NewPassword {
    NewPassword::check(password, password).expect("a good password")
}

pub(super) fn enable(password: &str) -> KeyInput {
    KeyInput::Enable(new(password))
}

pub(super) fn change(password: &str) -> KeyInput {
    KeyInput::Change {
        current: Password::new(FIRST),
        new: new(password),
    }
}

pub(super) fn renew() -> KeyInput {
    KeyInput::Renew(Password::new(FIRST))
}

pub(super) fn disable() -> KeyInput {
    KeyInput::Disable(Password::new(FIRST))
}

pub(super) fn enter(password: &str) -> KeyInput {
    KeyInput::Enter(Password::new(password))
}

impl Rig {
    /// 보이는 키를 파일에 쓴다.
    pub(crate) fn write_key_file(&mut self, key: &NewKey) {
        assert!(self.service.start_key_file(key, DISMISS).is_some());
        let path = PrivateText::from("/a".to_owned());
        self.service.key_file_written(key, path, true);
    }

    /// Hub가 로그인이 끝났다고 한다. 다시 로그인하면 받아 준다.
    pub(crate) fn expire(&mut self) {
        self.hub.end_login();
        self.ask(HubAsks {
            refresh: true,
            ..HubAsks::default()
        });
        self.until("the end", |state| {
            matches!(state.login, LoginState::Expired { .. })
        });
        self.hub.accept(OVERVIEW);
        self.hub.accept(TOKEN);
    }

    pub(crate) fn begin_keys(&mut self, listed: &Listed, input: KeyInput) {
        self.ask(HubAsks {
            key: Some(KeyAsk {
                listed: listed.clone(),
                input,
            }),
            ..HubAsks::default()
        });
    }

    /// 작업이 끝나고 목록까지 정해지기를 기다린다.
    pub(crate) fn run_keys(&mut self, listed: &Listed, input: KeyInput) {
        self.begin_keys(listed, input);
        self.until("the passphrase work", |state| {
            !state.keys.is_working() && state.slots != SlotsState::Loading
        });
    }

    /// 암호를 켜고 새 복구 키를 간직한 기기.
    pub(crate) fn encrypted() -> (Self, Listed) {
        let (mut rig, listed) = filled();
        rig.run_keys(&listed, enable(FIRST));
        rig.keep_key();
        let listed = rig.listed();
        (rig, listed)
    }

    pub(crate) fn key(&self) -> Option<NewKey> {
        self.state().keys.new_key.as_ref().map(|k| k.key.clone())
    }

    pub(super) fn keep_key(&mut self) {
        let key = self.key();
        assert!(key.is_some(), "a key is shown");
        self.ask(HubAsks {
            key_done: key,
            ..HubAsks::default()
        });
        assert_eq!(self.key(), None);
        self.record_told();
    }

    pub(super) fn sharing(&mut self) -> Option<Sharing> {
        self.listed().snapshot.sharing()
    }

    pub(super) fn told(&self) -> &KeyTold {
        match &self.state().keys.step {
            KeyStep::Told { told, .. } => told,
            other => panic!("{other:?}"),
        }
    }

    /// 요청이 닿지 않은 채 답을 잃는다.
    pub(crate) fn lose(&mut self, listed: &Listed, input: KeyInput) {
        self.hub.cut(KEYS, false);
        self.hub.cut(KEYS, false);
        self.run_keys(listed, input);
    }

    pub(crate) fn keys_end(&mut self, end: ChangeEnd, read_again: bool) {
        let (session, number) = match self.state().keys.step {
            KeyStep::Working { number, .. } => (self.state().session, number),
            _ => panic!("nothing is sent"),
        };
        let end = Finished { end, read_again };
        let own = OwnClears::default();
        self.answer(Answer::KeysChanged(session, number, end, None, own));
    }

    /// 답을 붙잡아 두고 `end`가 온 것처럼 한다. 붙잡은 진짜 답은 끝난 작업의 것이라 버려진다.
    pub(super) fn ends_with(&mut self, listed: &Listed, end: ChangeEnd, read_again: bool) {
        let (held, release) = self.hub.hold(KEYS);
        self.hub.refuse(KEYS, 400, "{}");
        self.begin_keys(listed, enable(NEXT));
        held.recv_timeout(WAIT).expect("the request");
        self.keys_end(end, read_again);
        drop(release);
        self.hub.accept(KEYS);
        self.until("the list", |state| state.slots != SlotsState::Loading);
    }
}

fn unsure_same(held: Option<HubHeldKey>) -> Option<HubConflict> {
    Some(HubConflict {
        unsure: true,
        same: true,
        held,
        ..HubConflict::default()
    })
}

pub(super) fn moved(unsure: bool) -> Option<HubConflict> {
    Some(HubConflict {
        unsure,
        ..HubConflict::default()
    })
}

/// 켜면 새 복구 키가 간직했다고 할 때까지 창을 닫아도 남고, 간직한 뒤에는 다음 실행이 알리지 않는다.
#[test]
fn a_new_key_stays_until_it_is_kept() {
    for kept in [true, false] {
        let (mut rig, listed) = filled();
        rig.run_keys(&listed, enable(FIRST));
        assert_eq!(rig.sharing(), Some(Sharing::Encrypted));
        assert_eq!(rig.state().keys.step, KeyStep::Idle);
        let key = rig.key().expect("a key");
        assert!(!key.replaces_another());
        rig.service.window_closed();
        rig.read_again();
        assert_eq!(rig.key(), Some(key));
        assert!(!rig.state().keys.gone, "it is here");
        assert_eq!((rig.events(), rig.state().conflict), (vec![], None));
        if kept {
            rig.keep_key();
            rig.read_again();
            assert!(!rig.state().keys.gone);
        }
        rig.restart();
        rig.open();
        let listed = rig.listed();
        assert_eq!(listed.snapshot.sharing(), Some(Sharing::Encrypted));
        assert_eq!(rig.state().keys.gone, !kept);
        assert_eq!(rig.key(), None);
        if kept {
            continue;
        }
        // 새로 읽거나 창을 닫아도 남고, 닫아야 사라진다.
        rig.saw();
        rig.service.window_closed();
        let listed = rig.read_again();
        assert!(rig.state().keys.gone);
        rig.ask(HubAsks {
            close_key_gone: Some(listed),
            ..HubAsks::default()
        });
        assert!(!rig.state().keys.gone);
        rig.record_told();
        rig.read_again();
        assert!(!rig.state().keys.gone);
        rig.restart();
        rig.open();
        rig.listed();
        assert!(!rig.state().keys.gone);
    }
}

/// 닫은 알림은 새로 읽지 않고 암호로 칸을 열어도 되살아나지 않는다. 그 뒤에 다른 새 키가 적용된 것을 읽으면 그것은 알린다.
#[test]
fn a_closed_notice_of_a_lost_key_stays_closed_after_the_password() {
    for closes in [true, false] {
        let (mut rig, listed) = filled();
        rig.run_keys(&listed, enable(FIRST));
        let listed = rig.listed();
        rig.lose(&listed, renew());
        rig.restart();
        rig.open();
        rig.listed();
        rig.sign_out();
        rig.sign_in();
        let locked = rig.listed();
        assert_eq!(locked.snapshot.sharing(), Some(Sharing::Locked));
        assert!(rig.state().keys.gone);
        if closes {
            rig.ask(HubAsks {
                close_key_gone: Some(locked.clone()),
                ..HubAsks::default()
            });
            assert!(!rig.state().keys.gone);
        }
        rig.run_keys(&locked, enter(FIRST));
        assert_eq!(rig.sharing(), Some(Sharing::Encrypted));
        assert_eq!(rig.state().keys.gone, !closes);

        assert_eq!(rig.hub.arrives(KEYS, 1), 200);
        rig.read_again();
        assert!(rig.state().keys.gone, "another key was made");
    }
}

/// 바꾸기와 새 복구 키는 앞의 키를 새 키로 바꾸고, 끄기는 보이던 키도 없앤다.
#[test]
fn each_change_leaves_the_key_it_made() {
    for (input, sharing, made) in [
        (change(NEXT), Sharing::Encrypted, true),
        (renew(), Sharing::Encrypted, true),
        (disable(), Sharing::Plain, false),
    ] {
        let (mut rig, listed) = filled();
        rig.run_keys(&listed, enable(FIRST));
        let first = rig.key().expect("a key");
        let listed = rig.listed();
        rig.run_keys(&listed, input);
        assert_eq!(rig.sharing(), Some(sharing));
        let now = rig.key();
        assert_eq!(now.is_some(), made);
        assert_ne!(now, Some(first));
        assert!(now.is_none_or(|key| key.replaces_another()));
        assert_eq!((rig.hub.count(KEYS), rig.events()), (2, vec![]));
    }
}

/// 틀린 암호는 아무것도 바꾸지 않고 팝업에 남는다. 본 뒤에 창을 닫거나 팝업을 닫으면 사라진다.
#[test]
fn a_wrong_password_stays_in_the_popup() {
    for close in [true, false] {
        let (mut rig, listed) = Rig::encrypted();
        let wrong = KeyInput::Disable(Password::new(THEIRS));
        rig.run_keys(&listed, wrong);
        assert_eq!(rig.told(), &KeyTold::Wrong);
        assert_eq!(rig.hub.count(KEYS), 1);
        if close {
            rig.ask(HubAsks {
                close_key_work: true,
                ..HubAsks::default()
            });
        } else {
            rig.service.window_closed();
            assert_eq!(rig.told(), &KeyTold::Wrong, "it was not seen");
            rig.saw();
            rig.service.window_closed();
        }
        assert_eq!(rig.state().keys.step, KeyStep::Idle);
    }
}

/// 다른 기기가 암호를 켜면 이 컴퓨터는 암호를 한 번 묻고, 맞으면 칸이 열려 저장으로 이어질 수 있다.
#[test]
fn entering_the_password_opens_the_slots() {
    let (mut rig, _) = filled();
    rig.hub.stored(|stored| stored.other_sets_password(THEIRS));
    let locked = rig.read_again();
    assert_eq!(locked.snapshot.sharing(), Some(Sharing::Locked));
    let slot = SlotId::new(1).expect("a slot");
    assert!(locked.snapshot.to_save(slot).is_none());
    rig.run_keys(&locked, enter(FIRST));
    assert_eq!(rig.told(), &KeyTold::Wrong);

    rig.run_keys(&locked, enter(THEIRS));
    assert_eq!(rig.state().keys.step, KeyStep::Idle);
    let open = rig.listed();
    assert_ne!(open, locked);
    assert_eq!(open.snapshot.sharing(), Some(Sharing::Encrypted));
    assert!(open.snapshot.to_save(slot).is_some());
    assert!(rig.store.state().items.contains_key(&Item::DataKey));
    assert_eq!((rig.key(), rig.hub.count(KEYS)), (None, 0));

    // 이 컴퓨터의 키가 옛것이 됐다.
    rig.hub.stored(|stored| stored.other_sets_password(NEXT));
    let locked = rig.read_again();
    assert!(locked.snapshot.has_other_key());
    assert_eq!(rig.state().conflict, None);
}

/// 암호 입력은 Hub에 쓰지 않으므로 본 충돌과 비우기의 결과를 지우지 않는다. 새로고침과 다른 암호 작업은 지운다.
#[test]
fn entering_the_password_leaves_what_was_told_before() {
    for enters in [true, false] {
        let (mut rig, listed) = filled();
        rig.hub.refuse(CLEAR_1, 400, "{}");
        rig.begin_clear(&listed, 1);
        rig.until("the slot", |state| state.clearing.is_empty());
        let listed = rig.listed();
        if enters {
            rig.hub.stored(|stored| stored.other_sets_password(THEIRS));
        } else {
            rig.hub
                .stored(|stored| stored.other_saves(1, &document("newer", "")));
        }
        rig.run_keys(&listed, enable(FIRST));
        rig.read_again();
        assert_eq!(rig.state().conflict, moved(false));
        let results: Vec<_> = rig.state().results.iter().map(|r| r.id).collect();
        assert_eq!(results.len(), 1);
        rig.ask(HubAsks {
            saw: Seen {
                results: results.iter().copied().collect(),
                ..Seen::ALL
            },
            ..HubAsks::default()
        });
        let now = rig.listed();
        if enters {
            for password in [FIRST, THEIRS] {
                rig.run_keys(&now, enter(password));
                assert_eq!(rig.state().conflict, moved(false), "{password}");
                assert_eq!(rig.state().results.len(), 1, "{password}");
            }
        } else {
            rig.run_keys(&now, enable(FIRST));
            assert_eq!(rig.state().conflict, None);
            assert_eq!(rig.state().results, []);
        }
    }
}

/// 메모리가 모자라 시험하지 못한 암호는 틀렸다고 하지 않는다.
#[test]
fn a_password_that_could_not_be_tried_is_not_wrong() {
    let (mut rig, _) = filled();
    rig.hub.stored(|stored| stored.other_sets_password(THEIRS));
    let locked = rig.read_again();
    rig.begin_keys(&locked, enter(THEIRS));
    let KeyStep::Working { number, .. } = rig.state().keys.step else {
        panic!("it is being tried");
    };
    let session = rig.state().session;
    let end = tasty_hub_account::UnlockEnd::NoMemory;
    rig.answer(Answer::Unlocked(session, number, end));
    let failed = KeyTold::Failed {
        reason: Some(HubReason::Memory),
        cleared: false,
    };
    assert_eq!(rig.told(), &failed);
}

/// 사용자가 본 상태가 아니면 보내지 않고 거둔다. 암호 입력은 말없이, 변경은 충돌로 알린다.
#[test]
fn a_change_is_not_sent_for_a_state_that_was_not_shown() {
    let (mut rig, listed) = filled();
    rig.hub
        .stored(|stored| stored.other_saves(0, &document("newer", "")));
    rig.read_again();
    rig.run_keys(&listed, enable(FIRST));
    assert_eq!(rig.state().keys.step, KeyStep::Idle);
    assert_eq!(rig.state().conflict, moved(false));
    assert_eq!(rig.key(), None);

    rig.hub.stored(|stored| stored.other_sets_password(THEIRS));
    let locked = rig.read_again();
    rig.hub.stored(|stored| stored.other_sets_password(NEXT));
    rig.saw();
    rig.read_again();
    assert_eq!(rig.state().conflict, None);
    // 키가 바뀐 것을 먼저 말한다. 여전히 잠겨 있으므로 다시 누르면 연다.
    rig.run_keys(&locked, enter(NEXT));
    assert_eq!(rig.told(), &KeyTold::OtherKey);
    assert_eq!(rig.state().conflict, None);
    assert_eq!(rig.sharing(), Some(Sharing::Locked));
    let now = rig.listed();
    rig.run_keys(&now, enter(NEXT));
    assert_eq!(rig.state().keys.step, KeyStep::Idle);
    assert_eq!(rig.sharing(), Some(Sharing::Encrypted));
    assert_eq!(
        (rig.hub.count(KEYS), rig.hub.count(OVERVIEW) > 0),
        (0, true)
    );
}

/// 답을 잃은 변경은 새 키와 함께 들고 있다가, 늦게 닿으면 성공처럼 키를 보이고 알림을 거둔다.
#[test]
fn a_change_that_arrives_late_shows_its_key() {
    for (task, held) in [
        (KeyTask::Enable, HubHeldKey::First),
        (KeyTask::Change, HubHeldKey::Next),
    ] {
        let (mut rig, listed) = match task {
            KeyTask::Enable => filled(),
            _ => Rig::encrypted(),
        };
        let before = rig.hub.count(KEYS);
        rig.lose(
            &listed,
            match task {
                KeyTask::Enable => enable(FIRST),
                _ => change(NEXT),
            },
        );
        assert_eq!(rig.state().conflict, unsure_same(Some(held)));
        assert_eq!((rig.key(), rig.events()), (None, vec![]));
        // 본 것은 새로 읽으면 사라지지만 키는 계속 든다.
        rig.saw();
        rig.read_again();
        assert_eq!(rig.state().conflict, None);

        assert_eq!(rig.hub.arrives(KEYS, before), 200);
        rig.read_again();
        assert_eq!(rig.sharing(), Some(Sharing::Encrypted));
        assert!(rig.key().is_some());
        assert_eq!(rig.state().conflict, None);
        assert_eq!(rig.hub.count(KEYS), before + 2, "it is not sent again");
    }
}

/// 들고 있던 변경은 상태가 달라지면 끝난다. 저장 칸만 바뀌었으면 되지 않은 것이 확실하고, 키가 바뀌었으면 모른다.
#[test]
fn a_held_change_ends_when_the_account_moves_on() {
    for keys in [false, true] {
        for seen in [false, true] {
            let (mut rig, listed) = filled();
            rig.lose(&listed, enable(FIRST));
            if seen {
                rig.saw();
            }
            rig.hub.stored(|stored| {
                if keys {
                    stored.other_sets_password(THEIRS);
                } else {
                    stored.other_saves(0, &document("newer", ""));
                }
            });
            rig.read_again();
            let told = if seen { None } else { moved(keys) };
            assert_eq!(rig.state().conflict, told, "{keys} {seen}");
            assert_eq!(rig.key(), None);
            assert!(!rig.service.held.attempts.has_pending());
            assert_ne!(rig.hub.arrives(KEYS, 0), 200);
            rig.saw();
            rig.read_again();
            assert_eq!(rig.state().conflict, None);
        }
    }
}

/// 같은 상태에서 두 번 바꾸려다 둘 다 답을 잃었다. 앞의 것이 되었으면 그 키를 보이고, 뒤의 것이 다른 일이었을 때만 되지
/// 않았다고 한다. 뒤의 것이 되었으면 앞의 것은 말하지 않는다.
#[test]
fn an_earlier_try_that_was_made_is_told_with_its_key() {
    type Input = fn() -> KeyInput;
    let cases: [(Input, usize, Option<HubConflict>); 4] = [
        (|| change(NEXT), 0, None),
        (|| change(THEIRS), 0, moved(false)),
        (disable, 0, moved(false)),
        (|| change(THEIRS), 2, None),
    ];
    for (case, (second, arrives, told)) in cases.into_iter().enumerate() {
        let (mut rig, listed) = Rig::encrypted();
        rig.lose(&listed, change(NEXT));
        rig.saw();
        rig.lose(&listed, second());
        assert_eq!(
            rig.state().conflict,
            unsure_same(Some(HubHeldKey::Next)),
            "{case}"
        );
        // 첫 요청은 암호를 켠 것이다.
        assert_eq!(rig.hub.arrives(KEYS, 1 + arrives), 200);
        rig.read_again();
        assert!(rig.key().is_some(), "{case}");
        assert_eq!(rig.state().conflict, told, "{case}");
        assert!(!rig.service.held.attempts.has_pending(), "{case}");
    }
}

/// 새 키를 간직하기 전에 보낸 다음 변경이 답을 잃었다. 앞의 키는 그대로 보이고 뒤의 키는 따로 들고 있는다.
#[test]
fn a_key_that_is_shown_is_not_mixed_with_the_next() {
    let (mut rig, listed) = filled();
    rig.run_keys(&listed, enable(FIRST));
    let first = rig.key().expect("a key");
    let listed = rig.listed();
    rig.lose(&listed, renew());
    assert_eq!(rig.key(), Some(first.clone()));
    assert_eq!(rig.state().conflict, unsure_same(Some(HubHeldKey::Next)));
    rig.hub.arrives(KEYS, 1);
    rig.read_again();
    let second = rig.key().expect("a key");
    assert_ne!(first, second);
    assert_eq!(rig.state().conflict, None);
    // 다른 기기가 또 바꾸면 보이던 키로는 아무것도 열 수 없다.
    rig.hub.stored(|stored| {
        stored.unlock(FIRST);
        stored.other_sets_password(THEIRS);
    });
    rig.read_again();
    assert_eq!(rig.key(), None);
}

/// 앞의 키가 보이는 동안 답을 잃은 변경은 칸만 바뀌면 되지 않은 것이 확실하다. 앞의 키는 그대로 보이고, 모르는 앞의 비우기가
/// 있었으면 그것까지 되지 않았다고는 하지 않는다. 이전 응답은 아무것도 정하지 않는다.
#[test]
fn a_later_try_ends_while_the_earlier_key_stays() {
    let inputs: [fn() -> KeyInput; 2] = [renew, disable];
    for input in inputs {
        for unknown in [false, true] {
            let (mut rig, listed) = filled();
            rig.run_keys(&listed, enable(FIRST));
            let first = rig.key().expect("a key");
            rig.hub.stored(|stored| stored.unlock(FIRST));
            let mut listed = rig.listed();
            if unknown {
                rig.hub.cut(CLEAR_1, false);
                rig.hub.cut(CLEAR_1, false);
                rig.begin_clear(&listed, 1);
                rig.until("the slot", |state| state.clearing.is_empty());
                listed = rig.listed();
            }
            rig.lose(&listed, input());
            assert!(rig.service.held.attempts.has_pending());

            let newest = rig.hub.stored(|stored| {
                let newest = stored.revision;
                stored.revision = newest - 1;
                newest
            });
            rig.read_again();
            assert!(rig.service.held.attempts.has_pending(), "an older answer");
            rig.hub.stored(|stored| {
                stored.revision = newest;
                stored.other_saves(1, &document("newer", ""));
            });
            rig.read_again();
            assert_eq!(rig.state().conflict, moved(unknown));
            assert_eq!(rig.key(), Some(first));
            assert!(!rig.service.held.attempts.has_pending());
        }
    }
}

/// 간직하지 못한 키의 알림은 그 키가 아직 쓰일 때만 보인다. 막히거나 읽지 못한 동안과 다른 계정에서는 말하지 않고 기억한다.
#[test]
fn a_key_that_is_gone_is_told_while_it_is_in_use() {
    let (mut rig, listed) = filled();
    rig.run_keys(&listed, enable(FIRST));
    rig.restart();
    let key_state = rig.hub.stored(|stored| stored.key_state.clone());
    let newer = json!({ "v": 9, "mode": "plain", "key_epoch": 1 });
    rig.hub.stored(|stored| stored.key_state = Some(newer));
    rig.open();
    assert!(rig.listed().snapshot.block().is_some());
    assert!(!rig.state().keys.gone);
    rig.hub.stored(|stored| stored.key_state = key_state);
    rig.hub.refuse(OVERVIEW, 503, "{}");
    rig.ask(HubAsks {
        refresh: true,
        ..HubAsks::default()
    });
    rig.until("the failure", |state| {
        matches!(state.slots, SlotsState::Failed(_))
    });
    assert!(!rig.state().keys.gone);
    rig.hub.accept(OVERVIEW);
    rig.read_again();
    assert!(rig.state().keys.gone);

    // 로그아웃하면 키가 없어 잠기지만 알림은 다시 보인다.
    rig.sign_out();
    assert!(!rig.state().keys.gone);
    rig.sign_in();
    assert_eq!(rig.listed().snapshot.sharing(), Some(Sharing::Locked));
    assert!(rig.state().keys.gone);

    rig.hub.stored(|stored| {
        stored.unlock(FIRST);
        stored.other_sets_password(THEIRS);
    });
    rig.read_again();
    assert!(!rig.state().keys.gone, "another key took its place");
}

/// 되지 않은 것이 확실해진 암호 변경은 함께 거절된 비우기를 모른다고 하게 하지 않는다. 모르는 저장이나 비우기가 남았거나 키가 바뀌어
/// 암호 변경을 끝내 모르면 모른다고 한다. 거절된 뒤 읽지 못했다가 읽은 때도 같다.
#[test]
fn a_change_that_was_not_made_does_not_blur_a_refused_clear() {
    for (other_unknown, keys) in [(false, false), (true, false), (false, true)] {
        for unread in [false, true] {
            let (mut rig, listed) = filled();
            if other_unknown {
                let slot = SlotId::new(2).expect("a slot");
                let sent = listed.snapshot.mark();
                rig.service.held.not_known(Change::Save, slot, sent);
            }
            rig.lose(&listed, enable(FIRST));
            rig.saw();
            let listed = rig.listed();
            rig.hub.stored(|stored| {
                if keys {
                    stored.other_sets_password(THEIRS);
                } else {
                    stored.other_saves(0, &document("newer", ""));
                }
            });
            if unread {
                rig.hub.refuse(OVERVIEW, 503, "{}");
            }
            rig.begin_clear(&listed, 1);
            rig.until("the slot", |state| {
                state.clearing.is_empty() && state.slots != SlotsState::Loading
            });
            if unread {
                assert_eq!(rig.state().conflict.map(|words| words.unsure), Some(true));
                rig.hub.accept(OVERVIEW);
                rig.read_again();
            }
            let told = rig.state().conflict;
            assert_eq!(told, moved(other_unknown || keys), "{unread}");
            assert_eq!(rig.events(), [HubEvent::Conflict]);
        }
    }
}

/// 거절된 변경은 되지 않은 것이 확실하다. 이어서 읽지 못하면 짐작으로 알리고, 목록이 오면 다시 정한다.
#[test]
fn a_refused_change_waits_for_the_list() {
    let (mut rig, listed) = filled();
    rig.hub
        .refuse(KEYS, 409, r#"{"code":"account_revision_mismatch"}"#);
    rig.hub.refuse(OVERVIEW, 503, "{}");
    rig.run_keys(&listed, enable(FIRST));
    assert_eq!(rig.state().keys.step, KeyStep::Idle);
    assert_eq!(rig.state().conflict, moved(false));
    assert!(matches!(rig.state().slots, SlotsState::Failed(_)));
    rig.saw();
    rig.hub.accept(KEYS);
    rig.hub.accept(OVERVIEW);
    rig.hub
        .stored(|stored| stored.other_saves(0, &document("newer", "")));
    rig.read_again();
    assert_eq!(rig.state().conflict, moved(false), "it is told again");
    rig.saw();
    rig.read_again();
    assert_eq!(rig.state().conflict, None);
    assert!(!rig.service.held.attempts.has_pending());
}

/// 이번 시도가 한도로 거절되면 이번 것만 버린다. 앞서 답을 잃은 변경은 그대로 들고 있는다.
#[test]
fn a_refusal_keeps_the_earlier_try() {
    let (mut rig, listed) = filled();
    rig.lose(&listed, enable(FIRST));
    rig.saw();
    rig.hub.refuse(KEYS, 429, r#"{"code":"rate_limited"}"#);
    rig.run_keys(&listed, enable(NEXT));
    assert!(matches!(
        rig.told(),
        KeyTold::Failed {
            reason: Some(HubReason::Busy),
            cleared: false
        }
    ));
    rig.hub.accept(KEYS);
    assert!(rig.service.held.attempts.has_pending());
    assert_eq!(rig.hub.arrives(KEYS, 0), 200);
    rig.read_again();
    assert!(rig.key().is_some());
}

/// 보내지 않고 멈춘 작업은 다시 읽은 목록이 정한다. 그대로면 팝업에 남아 다시 누를 수 있고, 스스로 다시 보내지 않는다.
#[test]
fn a_change_that_was_not_sent_is_decided_by_the_list() {
    let not_sent = |cleared| ChangeEnd::NotSent { cleared };
    for cleared in [false, true] {
        let (mut rig, listed) = filled();
        rig.ends_with(&listed, not_sent(cleared), true);
        let failed = KeyTold::Failed {
            reason: None,
            cleared,
        };
        assert_eq!(rig.told(), &failed);
        let KeyStep::Told { listed: base, .. } = &rig.state().keys.step else {
            panic!("it is told");
        };
        assert_ne!(base, &listed, "the next try starts from the new list");
        assert_eq!((rig.hub.count(KEYS), rig.state().conflict), (1, None));

        let (mut rig, listed) = filled();
        rig.hub.stored(|stored| stored.other_sets_password(THEIRS));
        rig.ends_with(&listed, not_sent(cleared), true);
        assert_eq!(rig.state().keys.step, KeyStep::Idle);
        let told = HubConflict {
            cleared,
            ..HubConflict::default()
        };
        assert_eq!(rig.state().conflict, Some(told));

        let (mut rig, listed) = filled();
        rig.hub.refuse(OVERVIEW, 503, "{}");
        rig.ends_with(&listed, not_sent(cleared), true);
        let failed = KeyTold::Failed {
            reason: Some(HubReason::Server),
            cleared,
        };
        assert_eq!(rig.told(), &failed);
        rig.hub.accept(OVERVIEW);
        // 다시 누르면 먼저 읽는다.
        let KeyStep::Told { listed: base, .. } = rig.state().keys.step.clone() else {
            panic!("it is told");
        };
        rig.run_keys(&base, enable(FIRST));
        assert!(rig.key().is_some());
    }

    // 비운 칸이 없으면 저장 칸은 다른 곳에서 바뀐 것이다.
    let (mut rig, listed) = filled();
    rig.hub
        .stored(|stored| stored.other_saves(0, &document("newer", "")));
    rig.ends_with(&listed, not_sent(false), true);
    assert_eq!(rig.state().keys.step, KeyStep::Idle);
    assert_eq!(rig.state().conflict, moved(false));
}

/// 목록이 없으면 먼저 읽고, 읽지 못하면 팝업에 까닭을 남긴다.
#[test]
fn a_change_reads_the_list_first_when_there_is_none() {
    let (mut rig, listed) = filled();
    rig.hub.refuse(OVERVIEW, 503, "{}");
    rig.ask(HubAsks {
        refresh: true,
        ..HubAsks::default()
    });
    rig.until("the failure", |state| {
        matches!(state.slots, SlotsState::Failed(_))
    });
    let reads = rig.hub.count(OVERVIEW);
    rig.run_keys(&listed, enable(FIRST));
    assert!(rig.hub.count(OVERVIEW) > reads);
    assert_eq!(rig.hub.count(KEYS), 0);
    assert!(matches!(
        rig.told(),
        KeyTold::Failed {
            reason: Some(_),
            ..
        }
    ));
    rig.hub.accept(OVERVIEW);
    rig.run_keys(&listed, enable(FIRST));
    assert!(rig.key().is_some());
}

/// 확정된 뒤 키 저장소에 두지 못한 것은 변경의 실패가 아니다. 새 변경도 보내지 않는다.
#[test]
fn a_key_that_cannot_be_kept_here_does_not_undo_the_change() {
    let (mut rig, listed) = filled();
    rig.record_cannot_be_written();
    rig.store.state().set_error = Some(denied());
    rig.run_keys(&listed, enable(FIRST));
    assert_eq!(rig.state().keys.step, KeyStep::Idle);
    assert!(rig.key().is_some());
    assert_eq!(rig.sharing(), Some(Sharing::Encrypted));
    rig.until("the record", |state| state.record_unsaved.is_some());
    assert_eq!((rig.state().conflict, rig.hub.count(KEYS)), (None, 1));
}

/// 데이터 키만 키 저장소에 두지 못한 것은 로그인을 둔 곳과 따로 남는다. 바로 확정된 변경, 늦게 확정된 변경, 암호 입력이 모두 같다.
#[test]
fn a_data_key_that_was_not_stored_is_known_apart_from_the_login() {
    for refused in [true, false] {
        for way in ["made", "made late", "entered"] {
            let (mut rig, listed) = filled();
            assert_eq!(rig.state().keys.storage, None);
            rig.store.state().data_key_error = refused.then(denied);
            match way {
                "made" => rig.run_keys(&listed, enable(FIRST)),
                "made late" => {
                    rig.lose(&listed, enable(FIRST));
                    rig.hub.arrives(KEYS, 0);
                    rig.read_again();
                }
                _ => {
                    rig.hub.stored(|stored| stored.other_sets_password(THEIRS));
                    let locked = rig.read_again();
                    rig.begin_keys(&locked, enter(THEIRS));
                    // 답을 거둔 바로 뒤에도 로그인을 둔 곳은 그대로다.
                    rig.until("the passphrase work", |state| {
                        assert_eq!(state.login, super::stored());
                        !state.keys.is_working()
                    });
                }
            }
            rig.until("where the key is", |state| state.keys.storage.is_some());
            rig.record_told();
            let expected = if refused {
                Storage::MemoryNoKeyStore(denied())
            } else {
                Storage::System
            };
            rig.read_again();
            assert_eq!(rig.state().keys.storage, Some(expected), "{way}");
            assert_eq!(rig.state().login, super::stored(), "{way}");
            assert_eq!(rig.sharing(), Some(Sharing::Encrypted), "{way}");
            assert_eq!(rig.state().record_unsaved, None);
            rig.sign_out();
            assert_eq!(rig.state().keys, KeysState::default());
        }
    }
}

/// 키만 저장했으면 다음 실행은 로그인만 묻는다. 같은 계정으로 돌아오면 암호 없이 열린다.
#[test]
fn a_stored_data_key_opens_the_slots_after_signing_in_again() {
    let mut rig = Rig::new();
    rig.store.state().set_error = Some(denied());
    rig.open();
    rig.sign_in();
    rig.store.state().set_error = None;
    let listed = rig.listed();
    rig.run_keys(&listed, enable(FIRST));
    rig.keep_key();
    rig.until("where the key is", |state| {
        state.keys.storage == Some(Storage::System)
    });
    let login = LoginState::SignedIn {
        storage: Storage::MemoryNoKeyStore(denied()),
    };
    assert_eq!(rig.state().login, login);
    rig.restart();
    rig.open();
    assert!(matches!(rig.state().login, LoginState::SignedOut { .. }));
    rig.sign_in();
    assert_eq!(rig.sharing(), Some(Sharing::Encrypted));
}

/// 작업하는 동안 또 누른 것은 받지 않는다. 받으면 먼저 보낸 변경의 답과 새 키를 잃는다.
#[test]
fn a_second_press_does_not_replace_the_change_that_was_sent() {
    let (mut rig, listed) = filled();
    let (held, release) = rig.hub.hold(KEYS);
    rig.begin_keys(&listed, enable(FIRST));
    held.recv_timeout(WAIT).expect("the request");
    let sent = rig.state().keys.step.clone();
    rig.begin_keys(&listed, enable(NEXT));
    assert_eq!(rig.state().keys.step, sent);
    drop(release);
    rig.until("the change", |state| {
        !state.keys.is_working() && state.slots != SlotsState::Loading
    });
    assert!(rig.key().is_some());
    assert_eq!((rig.hub.count(KEYS), rig.state().conflict), (1, None));
}

/// 작업하는 동안에는 로그아웃할 수 없다. 끝난 뒤 로그아웃하면 새 키를 버린다.
#[test]
fn signing_out_waits_for_the_change() {
    let (mut rig, listed) = filled();
    let (held, release) = rig.hub.hold(KEYS);
    rig.begin_keys(&listed, enable(FIRST));
    held.recv_timeout(WAIT).expect("the request");
    rig.ask_sign_out();
    assert_eq!(rig.state().sign_out, SignOutStep::Idle);
    assert_eq!(rig.hub.count(REVOKE), 0);
    drop(release);
    rig.until("the change", |state| state.keys.new_key.is_some());
    rig.sign_out();
    assert_eq!(rig.state().keys, KeysState::default());
    assert_eq!(rig.hub.count(REVOKE), 1);
}

/// 만료돼도 보이던 키와 모르는 변경은 남아 같은 계정으로 돌아오면 이어지고, 다른 계정이면 버린다.
#[test]
fn an_expired_login_keeps_what_belongs_to_its_account() {
    for other in [false, true] {
        let (mut rig, listed) = filled();
        rig.run_keys(&listed, enable(FIRST));
        let shown = rig.key();
        let listed = rig.listed();
        rig.lose(&listed, renew());
        rig.hub.end_login();
        rig.ask(HubAsks {
            refresh: true,
            ..HubAsks::default()
        });
        rig.until("the end", |state| {
            matches!(state.login, LoginState::Expired { .. })
        });
        assert_eq!(rig.state().login, LoginState::Expired { unsure: true });
        assert_eq!(rig.key(), shown);
        rig.hub.accept(OVERVIEW);
        rig.hub.accept(TOKEN);
        rig.hub.arrives(KEYS, 1);
        if other {
            rig.hub
                .stored(|stored| stored.account = Some(OTHER_ACCOUNT));
        }
        rig.sign_in();
        rig.listed();
        if other {
            assert_eq!(rig.state().keys.new_key, None);
            assert!(!rig.service.held.attempts.has_pending());
        } else {
            assert!(rig.key().is_some());
            assert_ne!(rig.key(), shown, "the later one arrived");
        }
    }
}

/// 열리지 않는 칸은 묻고 나서 비운다. 그만두면 아무것도 비우지 않는다.
#[test]
fn damaged_slots_are_asked_about_first() {
    for go_on in [false, true] {
        let (mut rig, _) = filled();
        rig.hub
            .stored(|stored| stored.set(0, Some(b"broken".to_vec())));
        let listed = rig.read_again();
        rig.run_keys(&listed, enable(FIRST));
        let KeyStep::Damaged { slots, .. } = &rig.state().keys.step else {
            panic!("{:?}", rig.state().keys.step);
        };
        let numbers: Vec<u8> = slots.iter().map(|slot| slot.n).collect();
        assert_eq!(numbers, [1]);
        assert_eq!((rig.hub.count(CLEAR_1), rig.hub.count(KEYS)), (0, 0));
        rig.ask(HubAsks {
            clean_slots: go_on,
            close_key_work: !go_on,
            ..HubAsks::default()
        });
        rig.until("the end", |state| {
            state.keys.step == KeyStep::Idle && state.slots != SlotsState::Loading
        });
        assert_eq!(rig.hub.count(CLEAR_1), usize::from(go_on));
        assert_eq!(rig.key().is_some(), go_on);
        let now = rig.listed();
        let empty = matches!(
            now.snapshot.slots().expect("usable")[0].shape,
            SlotShape::Empty
        );
        assert_eq!(empty, go_on);
    }
}

/// 손상된 칸을 비운 뒤 실패를 말하는 팝업에서 새 목록이 오기 전에 다시 누른다. 이 컴퓨터가 비운 것은 남의 변경이 아니므로 새
/// 목록으로 이어 간다. 그사이 읽지 못했어도 같다. 암호나 다른 칸이 바뀌었으면 보내지 않고, 비웠다는 말과 함께 충돌을 알린다.
#[test]
fn pressing_again_before_the_list_goes_on_after_a_cleaning() {
    for case in ["read", "not read", "changed", "other slot"] {
        let (mut rig, _) = filled();
        rig.hub
            .stored(|stored| stored.set(0, Some(b"broken".to_vec())));
        let listed = rig.read_again();
        rig.run_keys(&listed, enable(FIRST));
        let (sending, sent) = rig.hub.hold(KEYS);
        rig.hub.refuse(KEYS, 400, "{}");
        rig.ask(HubAsks {
            clean_slots: true,
            ..HubAsks::default()
        });
        sending.recv_timeout(WAIT).expect("the change");
        let (reading, read) = rig.hub.hold(OVERVIEW);
        match case {
            "not read" => rig.hub.refuse(OVERVIEW, 503, "{}"),
            "changed" => rig.hub.stored(|stored| stored.other_sets_password(THEIRS)),
            "other slot" => rig
                .hub
                .stored(|stored| stored.other_saves(1, &document("theirs", ""))),
            _ => {}
        }
        drop(sent);
        rig.until("the failure", |state| !state.keys.is_working());
        reading.recv_timeout(WAIT).expect("the list");
        let failed = |cleared| KeyTold::Failed {
            reason: Some(HubReason::Server),
            cleared,
        };
        assert_eq!(rig.told(), &failed(true), "{case}");
        assert_eq!(rig.state().slots, SlotsState::Loading);
        rig.hub.accept(KEYS);
        let base = |rig: &Rig| match &rig.state().keys.step {
            KeyStep::Told { listed, .. } => listed.clone(),
            other => panic!("{other:?}"),
        };
        let asked = base(&rig);
        rig.begin_keys(&asked, enable(FIRST));
        drop(read);
        if case == "not read" {
            rig.until("the reading", |state| !state.keys.is_working());
            assert_eq!(rig.told(), &failed(false));
            rig.hub.accept(OVERVIEW);
            let asked = base(&rig);
            rig.begin_keys(&asked, enable(FIRST));
        }
        rig.until("the passphrase work", |state| {
            !state.keys.is_working() && state.slots != SlotsState::Loading
        });
        let goes_on = matches!(case, "read" | "not read");
        let told = HubConflict {
            cleared: true,
            ..HubConflict::default()
        };
        assert_eq!(rig.state().conflict, (!goes_on).then_some(told), "{case}");
        assert_eq!(rig.key().is_some(), goes_on, "{case}");
        assert_eq!(rig.hub.count(KEYS), 1 + usize::from(goes_on), "{case}");
        if goes_on {
            // 목록을 본 뒤에 칸이 달라진 것은 남의 변경이다.
            rig.keep_key();
            let asked = rig.listed();
            rig.hub.stored(|stored| {
                stored.unlock(FIRST);
                stored.other_saves(1, &document("three", ""));
            });
            rig.read_again();
            rig.run_keys(&asked, enable(NEXT));
            assert_eq!(rig.state().conflict, moved(false), "{case}");
        }
    }
}

/// 손상된 칸 1을 비우다 답을 잃는다. `read`가 거짓이면 이어서 읽지도 못한다.
pub(super) fn loses_the_cleaning(read: bool) -> Rig {
    let (mut rig, _) = filled();
    rig.hub
        .stored(|stored| stored.set(0, Some(b"broken".to_vec())));
    let listed = rig.read_again();
    rig.run_keys(&listed, enable(FIRST));
    rig.hub.cut(CLEAR_1, false);
    rig.hub.cut(CLEAR_1, false);
    if !read {
        rig.hub.refuse(OVERVIEW, 503, "{}");
    }
    rig.ask(HubAsks {
        clean_slots: true,
        ..HubAsks::default()
    });
    rig.until("the end", |state| !state.keys.is_working());
    assert_eq!(rig.hub.count(KEYS), 0);
    rig
}

/// 비웠는지 모른 채 다시 눌렀는데 그 칸이 늦게 비워져 있어도 남의 변경으로 보지 않는다.
#[test]
fn pressing_again_goes_on_when_the_slot_was_cleared_late() {
    let mut rig = loses_the_cleaning(false);
    rig.hub.accept(OVERVIEW);
    rig.hub.stored(|stored| stored.set(0, None));
    rig.ask(HubAsks {
        clean_slots: true,
        ..HubAsks::default()
    });
    rig.until("the end", |state| !state.keys.is_working());
    assert_eq!(rig.state().conflict, None);
    assert!(rig.key().is_some());
    // 이어 간 변경이 끝을 말한다. 비운 것을 따로 알리지 않는다.
    rig.read_again();
    assert_eq!(rig.events(), []);
}

/// 손상된 칸을 비우다 답을 잃으면 그 칸을 기억한다. 뒤에 빈 칸을 보면 된 것으로 한 번 알리고, 로그인이 만료되어도 잊지 않는다.
#[test]
fn a_damaged_slot_that_was_cleared_late_is_told() {
    for (read, expires) in [(false, false), (true, false), (false, true)] {
        let mut rig = loses_the_cleaning(read);
        let KeyStep::Damaged { slots, failure, .. } = &rig.state().keys.step else {
            panic!("{:?}", rig.state().keys.step);
        };
        assert_eq!(slots.iter().map(|slot| slot.n).collect::<Vec<_>>(), [1]);
        assert_eq!(*failure, Some(HubReason::Server));
        assert_eq!(rig.events(), []);
        if expires {
            rig.hub.end_login();
            rig.ask(HubAsks {
                refresh: true,
                ..HubAsks::default()
            });
            rig.until("the end", |state| {
                matches!(state.login, LoginState::Expired { .. })
            });
            assert_eq!(rig.state().login, LoginState::Expired { unsure: true });
            rig.hub.accept(TOKEN);
        }
        rig.hub.accept(OVERVIEW);
        rig.hub.stored(|stored| stored.set(0, None));
        if expires {
            rig.sign_in();
            rig.listed();
            assert_eq!(rig.events(), [HubEvent::SignedIn, HubEvent::Cleared(1)]);
        } else {
            rig.read_again();
            assert_eq!(rig.events(), [HubEvent::Cleared(1)]);
        }
        assert_eq!(rig.state().conflict, None);
        rig.read_again();
        assert_eq!(rig.events(), []);
    }
}

/// 비웠는지 모르는 손상된 칸이 있으면 다음 변경이 거절되고 읽지 못했을 때 모두 되지 않았다고 하지 않는다. 다른 칸을 비운 것이
/// 확인된 것과도 다르다.
#[test]
fn a_refusal_after_an_unknown_cleaning_does_not_deny_it() {
    for lost in [true, false] {
        let mut rig = if lost {
            let mut rig = loses_the_cleaning(true);
            rig.ask(HubAsks {
                close_key_work: true,
                ..HubAsks::default()
            });
            rig
        } else {
            filled().0
        };
        rig.until("the list", |state| state.slots != SlotsState::Loading);
        let listed = rig.listed();
        let tried = Tried::on(&listed.snapshot);
        let refused = Attempt::refused(tried, false);
        rig.hub.refuse(OVERVIEW, 503, "{}");
        rig.service.held.attempts.add(refused);
        rig.ask(HubAsks {
            refresh: true,
            ..HubAsks::default()
        });
        rig.until("the failure", |state| {
            matches!(state.slots, SlotsState::Failed(_))
        });
        assert_eq!(rig.state().conflict, moved(lost));
    }
}

/// 답을 잃고 읽지도 못한 변경은 그대로 들고, 목록이 오면 정한다.
#[test]
fn an_unconfirmed_change_is_held_for_its_popup() {
    let (mut rig, listed) = filled();
    rig.hub.refuse(OVERVIEW, 503, "{}");
    rig.lose(&listed, enable(FIRST));
    let unsure = rig.state().keys.unsure().expect("not known");
    assert_eq!(unsure.change.task(), KeyTask::Enable);
    assert_eq!(unsure.held, Some(HubHeldKey::First));
    assert_eq!(rig.state().conflict, None);
    rig.ask_sign_out();
    assert_eq!(rig.state().sign_out, SignOutStep::Idle, "its key is held");
    rig.hub.accept(OVERVIEW);
    rig.hub.arrives(KEYS, 0);
    rig.read_again();
    assert_eq!(rig.state().keys.step, KeyStep::Idle);
    assert!(rig.key().is_some());
}

/// 답을 잃기 전에 맡긴 읽기가 변경이 된 것을 먼저 보아도, 들고 있던 데이터 키로 칸이 열린다.
#[test]
fn a_read_from_before_the_answer_was_lost_does_not_ask_for_the_password() {
    let (mut rig, listed) = filled();
    rig.lose(&listed, enable(FIRST));
    assert_eq!(rig.hub.arrives(KEYS, 0), 200);
    let login = rig.service.login.clone().expect("a login");
    let (sender, read) = channel();
    login.read(Vec::new(), move |result| drop(sender.send(result)));
    let read = read.recv_timeout(WAIT).expect("an answer");
    let locked = read.as_ref().expect("a list").sharing();
    assert_eq!(locked, Some(Sharing::Locked), "it does not know the change");
    rig.service.reads += 1;
    let number = rig.service.reads;
    rig.answer(Answer::Read(number, read));
    assert_eq!(rig.sharing(), Some(Sharing::Encrypted));
    assert!(rig.key().is_some());
    assert_eq!(rig.hub.count(KEYS), 2);
}

/// 확정된 새 복구 키는 데이터 키로 칸을 다시 읽기 전에 보인다. 그 읽기가 실패하거나 만료돼도 남고 파일로 쓸 수 있다. 다시 읽은
/// 뒤에도 그대로이고, 간직했다고 한 뒤에는 또 보이지 않는다. 시도가 둘이면 된 것의 키다.
#[test]
fn a_made_key_is_shown_before_the_slots_are_read_again() {
    for (made, expires, kept) in [
        (0, false, false),
        (1, false, true),
        (0, true, true),
        (1, true, false),
    ] {
        let case = (made, expires, kept);
        let (mut rig, listed) = filled();
        rig.lose(&listed, enable(FIRST));
        let sent = rig.hub.count(KEYS);
        rig.lose(&listed, enable(NEXT));
        assert_eq!(rig.key(), None);
        assert_eq!(rig.hub.arrives(KEYS, made * sent), 200);
        let login = rig.service.login.clone().expect("a login");
        let (sender, read) = channel();
        login.read(Vec::new(), move |result| drop(sender.send(result)));
        let read = read.recv_timeout(WAIT).expect("an answer");
        if expires {
            rig.hub.end_login();
        } else {
            rig.hub.refuse(OVERVIEW, 503, "{}");
        }
        // 확인하지 못했다는 팝업이 떠 있는 채로 온 답이다.
        let pending = rig.service.held.attempts.pending();
        rig.service.state.keys.step = KeyStep::Unsure(UnsureChange {
            change: pending[made].clone(),
            held: Some(HubHeldKey::First),
            checking: false,
        });
        rig.service.reads += 1;
        rig.answer(Answer::Read(rig.service.reads, read));
        let key = rig.key().expect("it is shown at once");
        assert_eq!(rig.state().keys.step, KeyStep::Idle);
        rig.until("the end of the reading", |state| {
            matches!(state.slots, SlotsState::Failed(_))
                || matches!(state.login, LoginState::Expired { .. })
        });
        assert_eq!(rig.key(), Some(key.clone()), "{case:?}");
        assert!(rig.service.start_key_file(&key, DISMISS).is_some());
        rig.service
            .key_file_written(&key, "/a".to_owned().into(), true);
        if kept {
            rig.ask(HubAsks {
                key_done: Some(key.clone()),
                ..HubAsks::default()
            });
        }
        rig.hub.accept(OVERVIEW);
        rig.hub.accept(TOKEN);
        if expires {
            rig.sign_in();
        } else {
            rig.ask(HubAsks {
                refresh: true,
                ..HubAsks::default()
            });
        }
        let now = rig.listed();
        assert_eq!(now.snapshot.sharing(), Some(Sharing::Encrypted), "{case:?}");
        assert!(!key.is_replaced_in(&now.snapshot), "{case:?}");
        assert_eq!(rig.key(), (!kept).then_some(key), "{case:?}");
        assert!(!rig.state().keys.gone);
    }
}

/// 키를 보였는데 칸을 다시 읽지 못했다. 그때 남기는 다른 시도의 말은 그 키를 아직 확인하지 못했다고 하지 않는다.
#[test]
fn a_key_that_is_shown_is_not_told_as_held() {
    let (mut rig, listed) = filled();
    rig.lose(&listed, enable(FIRST));
    assert_eq!(rig.hub.arrives(KEYS, 0), 200);
    let login = rig.service.login.clone().expect("a login");
    let (sender, read) = channel();
    login.read(Vec::new(), move |result| drop(sender.send(result)));
    let read = read.recv_timeout(WAIT).expect("an answer");
    rig.hub.refuse(OVERVIEW, 503, "{}");
    let other = Attempt::refused(Tried::on(&listed.snapshot), false);
    rig.service.held.attempts.add(other);
    rig.service.reads += 1;
    rig.answer(Answer::Read(rig.service.reads, read));
    rig.until("the end of the reading", |state| {
        matches!(state.slots, SlotsState::Failed(_))
    });
    assert!(rig.key().is_some());
    assert_eq!(rig.state().conflict, moved(true));
}

/// 확인해 보인 키도 그 뒤에 다른 기기가 암호를 바꿨으면 거둔다. 된 것을 알았으므로 그 변경도, 그것과 견준 다른 시도도
/// 모른다고 하지 않는다.
#[test]
fn a_made_key_goes_when_the_password_changed_after_it() {
    for second in [false, true] {
        let (mut rig, listed) = filled();
        rig.lose(&listed, enable(FIRST));
        if second {
            rig.lose(&listed, enable(NEXT));
        }
        assert_eq!(rig.hub.arrives(KEYS, 0), 200);
        let login = rig.service.login.clone().expect("a login");
        let (sender, read) = channel();
        login.read(Vec::new(), move |result| drop(sender.send(result)));
        let read = read.recv_timeout(WAIT).expect("an answer");
        rig.hub.stored(|stored| {
            stored.unlock(FIRST);
            stored.other_sets_password(THEIRS);
        });
        rig.service.reads += 1;
        rig.answer(Answer::Read(rig.service.reads, read));
        assert!(rig.key().is_some());
        assert_eq!(rig.sharing(), Some(Sharing::Locked));
        // 뒤의 시도는 다른 암호였으므로 되지 않은 것이 확실하다.
        let told = second.then(|| moved(false)).flatten();
        assert_eq!((rig.key(), rig.state().conflict), (None, told));
        assert!(!rig.service.held.has_unknown());
    }
}

/// 다른 곳의 변경으로 팝업만 닫혔으면, 그 말을 보기 전에 만료돼도 이 컴퓨터의 변경을 모른다고 하지 않는다.
#[test]
fn an_untouched_conflict_does_not_make_the_expiry_unsure() {
    let (mut rig, listed) = filled();
    rig.ask(HubAsks {
        keys_moved: Some(listed),
        ..HubAsks::default()
    });
    let told = rig.state().conflict.expect("a notice");
    assert!(told.untouched);
    rig.expire();
    assert_eq!(rig.state().login, LoginState::Expired { unsure: false });
}

/// 충돌 알림은 하나다. 보지 않은 것은 합치며 비운 사실과 모르는 일을 잃지 않고, 그대로라는 제목은 모두 그럴 때만 쓴다.
#[test]
fn conflicts_are_joined_without_losing_what_was_not_seen() {
    let (mut rig, listed) = filled();
    let tried = Tried::on(&listed.snapshot);
    let conflict = |cleared| ChangeEnd::Conflict {
        cleared,
        unsure: false,
        tried: tried.clone(),
    };
    rig.hub
        .stored(|stored| stored.other_saves(0, &document("newer", "")));
    rig.ends_with(&listed, conflict(true), true);
    let cleared = HubConflict {
        cleared: true,
        ..HubConflict::default()
    };
    assert_eq!(rig.state().conflict, Some(cleared));
    let now = rig.listed();
    rig.lose(&now, enable(FIRST));
    let both = HubConflict {
        cleared: true,
        unsure: true,
        same: false,
        untouched: false,
        held: Some(HubHeldKey::First),
    };
    assert_eq!(rig.state().conflict, Some(both));
    rig.saw();
    rig.read_again();
    assert_eq!(rig.state().conflict, None);
    assert!(rig.service.held.attempts.has_pending());
    // 모르는 암호 변경이 있는 동안 저장 칸의 충돌은 되지 않았다고만 하지 않는다.
    assert!(rig.service.held.has_unknown());
    assert!(!rig.service.held.has_unknown_slots());
}

/// 막힌 화면은 까닭을 스스로 말한다. 손상된 칸을 비운 사실만 따로 남긴다.
#[test]
fn a_blocked_list_leaves_only_what_was_cleared() {
    for cleared in [false, true] {
        let (mut rig, listed) = filled();
        let newer = json!({ "v": 9, "mode": "plain", "key_epoch": 1 });
        rig.hub.stored(|stored| stored.key_state = Some(newer));
        let end = ChangeEnd::Conflict {
            cleared,
            unsure: false,
            tried: Tried::on(&listed.snapshot),
        };
        rig.ends_with(&listed, end, true);
        assert!(rig.listed().snapshot.block().is_some());
        let told = HubConflict {
            cleared: true,
            ..HubConflict::default()
        };
        assert_eq!(rig.state().conflict, cleared.then_some(told));
    }
}

/// 거절된 이유가 로그인이면 만료로 끝난다.
#[test]
fn a_change_that_ends_with_the_login_expires_the_page() {
    for (end, unsure) in [
        (ChangeEnd::LoginEnded { cleared: false }, false),
        (ChangeEnd::LoginEnded { cleared: true }, true),
        (
            ChangeEnd::Refused {
                reason: Reason::Server,
                login_ended: true,
                cleared: false,
                tried: Tried::default(),
            },
            true,
        ),
    ] {
        let (mut rig, listed) = filled();
        for n in 1..=2 {
            rig.ask(HubAsks {
                saw_rows: [(listed.number, n)].into(),
                ..HubAsks::default()
            });
        }
        rig.ends_with(&listed, end, false);
        assert_eq!(rig.state().login, LoginState::Expired { unsure });
        assert_eq!(rig.state().keys, KeysState::default());
    }
}

/// 자리를 고르는 동안 계정이나 키가 바뀌었으면 파일에 쓰지 않는다.
#[test]
fn a_key_file_is_written_only_for_the_key_that_is_shown() {
    let (mut rig, listed) = filled();
    rig.run_keys(&listed, enable(FIRST));
    let first = rig.key().expect("a key");
    let text = rig.service.start_key_file(&first, "2026-12-25");
    let text = text.expect("the words");
    let own = first.recovery_key().expect("a key").to_text();
    let lines: Vec<_> = text.split('\n').collect();
    assert_eq!(lines.len(), 8);
    assert_eq!((lines[2], lines[7]), (own.as_str(), DISMISS));
    assert!(lines[6].contains("2026-12-25"));
    assert!(!text.contains(super::stored::NAME) && !text.contains(super::fake::ACCOUNT));
    assert!(
        rig.service.start_key_file(&first, DISMISS).is_none(),
        "once"
    );
    rig.service
        .key_file_written(&first, "/a".to_owned().into(), false);
    let shown = rig.state().keys.new_key.clone().expect("a key");
    assert_eq!((shown.saving, shown.save_failed), (false, true));
    assert_eq!(rig.events(), []);
    // 다시 쓰면 실패의 말이 사라진다. 로그인이 만료돼도 그 키를 들고 있는 동안에는 쓴다.
    rig.expire();
    assert!(rig.service.start_key_file(&first, DISMISS).is_some());
    let path = PrivateText::from("/a".to_owned());
    rig.service.key_file_written(&first, path.clone(), true);
    let shown = rig.state().keys.new_key.clone().expect("a key");
    assert_eq!((shown.saving, shown.save_failed), (false, false));
    assert_eq!(rig.events(), [HubEvent::KeySaved(path)]);

    rig.sign_in();
    let listed = rig.listed();
    rig.run_keys(&listed, renew());
    assert!(rig.service.start_key_file(&first, DISMISS).is_none());
    let second = rig.key().expect("a key");
    rig.sign_out();
    assert!(rig.service.start_key_file(&second, DISMISS).is_none());
    // 로그아웃한 뒤에 끝난 파일은 말하지 않는다.
    rig.events();
    let path = PrivateText::from("/b".to_owned());
    rig.service.key_file_written(&second, path, true);
    assert_eq!(rig.events(), []);
    rig.hub
        .stored(|stored| stored.account = Some(OTHER_ACCOUNT));
    rig.sign_in();
    rig.listed();
    assert!(rig.service.start_key_file(&second, DISMISS).is_none());
    // 앞 계정에서 쓰기 시작한 파일이 이제 끝났다.
    rig.events();
    let path = PrivateText::from("/b".to_owned());
    rig.service.key_file_written(&second, path, true);
    assert_eq!(rig.events(), []);
}

/// 암호, 복구 키, 데이터 키, 표시 이름, 칸의 내용은 로그와 상태의 `Debug`와 기록 파일에 없다.
#[test]
fn secrets_are_not_in_the_log_the_state_or_the_record() {
    let name = "secrets_are_not_in_the_log_the_state_or_the_record";
    if rerun_alone(module_path!(), name) {
        return;
    }
    let log = GlobalLog::install();
    let (mut rig, listed) = filled();
    let asks = HubAsks {
        key: Some(KeyAsk {
            listed: listed.clone(),
            input: enable(FIRST),
        }),
        ..HubAsks::default()
    };
    let mut out = format!("{asks:?}");
    rig.run_keys(&listed, enable(FIRST));
    let first = rig.key().expect("a key");
    out += &format!("{:?}", rig.state());
    let listed = rig.listed();
    rig.lose(&listed, renew());
    out += &format!("{:?}", rig.state());
    rig.run_keys(&listed, KeyInput::Disable(Password::new(THEIRS)));
    out += &format!("{:?}", rig.state());
    rig.record_told();
    out += &std::fs::read_to_string(rig.record()).expect("the record");
    let data_key = rig.store.state().items[&Item::DataKey].clone();
    // 확정된 뒤 이 컴퓨터에 두지 못한 것도 로그에 남는다.
    rig.store.state().set_error = Some(denied());
    rig.record_cannot_be_written();
    let listed = rig.listed();
    rig.run_keys(&listed, renew());
    rig.until("the record", |state| state.record_unsaved.is_some());
    let second = rig.key().expect("a key");
    out += &format!("{:?}", rig.state());
    let log = log.text();
    assert!(log.contains("Tasty Hub"), "nothing was logged: {log}");
    out += &log;
    let recovery = first.recovery_key().expect("a key").to_text();
    let after = second.recovery_key().expect("a key").to_text();
    let secrets = [
        FIRST,
        THEIRS,
        recovery.as_str(),
        after.as_str(),
        &recovery.replace('-', ""),
        &String::from_utf8_lossy(&data_key),
        &format!("{data_key:?}"),
        super::stored::NAME,
        "\"one\"",
    ];
    let found: Vec<_> = secrets.iter().filter(|s| out.contains(**s)).collect();
    assert!(found.is_empty(), "{found:?}");
    // 같은 글에서 비밀이 아닌 것은 찾는다.
    for word in ["KeyAsk", "NewKey", "Wrong", "key_notes", "Listed"] {
        assert!(out.contains(word), "{word}");
    }
}
