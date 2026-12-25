//! 복구, 모두 비우기, 손상된 칸, 되었는지 모르는 변경을 다시 확인하는 것.

use tasty_hub_account::{KeyTask, Mode, RecoveryKey, Sharing, SlotShape};
use tasty_ui_widgets::{HubConflict, HubHeldKey, HubReason};

use super::fake::{OTHER_ACCOUNT, OVERVIEW};
use super::key_tests::{FIRST, KEYS, new};
use super::result_tests::filled;
use super::stored::document;
use super::*;

const NEXT: &str = "PASS-next-88";
const THEIRS: &str = "PASS-theirs-88";
const CLEAR_1: &str = "DELETE /api/v1/me/settings/slots/1";

impl Rig {
    /// 암호를 켜고 새 복구 키를 적어 둔 기기.
    pub(crate) fn with_recovery_key() -> (Self, Listed, RecoveryKey) {
        let (mut rig, listed) = filled();
        rig.run_keys(&listed, KeyInput::Enable(new(FIRST)));
        let key = rig.key().expect("a key");
        let own = key.recovery_key().expect("a key").clone();
        rig.ask(HubAsks {
            key_done: Some(key),
            ..HubAsks::default()
        });
        rig.record_told();
        rig.hub.stored(|stored| stored.unlock(FIRST));
        let listed = rig.listed();
        (rig, listed, own)
    }

    /// 이 작업의 답을 잃고, 되었는지 읽지도 못한다.
    pub(crate) fn unsure(task: KeyTask) -> (Self, usize) {
        let (mut rig, listed, key) = match task {
            KeyTask::Enable => {
                let (rig, listed) = filled();
                (rig, listed, None)
            }
            _ => {
                let (rig, listed, key) = Self::with_recovery_key();
                (rig, listed, Some(key))
            }
        };
        let sent = rig.hub.count(KEYS);
        rig.hub.refuse(OVERVIEW, 503, "{}");
        rig.events();
        let current = || tasty_hub_account::Password::new(FIRST);
        rig.lose(
            &listed,
            match (task, key) {
                (KeyTask::Enable, _) => KeyInput::Enable(new(FIRST)),
                (KeyTask::Disable, _) => KeyInput::Disable(current()),
                (KeyTask::Recover, Some(recovery_key)) => KeyInput::Recover {
                    recovery_key,
                    new: new(NEXT),
                },
                (KeyTask::StartOver, _) => KeyInput::StartOver,
                (task, _) => panic!("{task:?}"),
            },
        );
        assert!(rig.state().keys.unsure().is_some(), "{:?}", rig.state());
        assert_eq!((rig.key(), rig.state().conflict), (None, None));
        rig.hub.accept(OVERVIEW);
        (rig, sent)
    }

    pub(crate) fn confirm(&mut self) {
        self.ask(HubAsks {
            confirm_change: true,
            ..HubAsks::default()
        });
        self.confirmed();
    }

    fn confirmed(&mut self) {
        self.until("the check", |state| {
            state.keys.unsure().is_none_or(|unsure| !unsure.checking)
                && state.slots != SlotsState::Loading
                && state.login != LoginState::Reading
        });
    }

    /// 확인의 답만 옮긴다. 함께 온 다른 답은 다음에 거두도록 남긴다.
    fn check_answered(&mut self) {
        let mut others = Vec::new();
        loop {
            let answer = self.service.answers_rx.recv_timeout(WAIT);
            match answer.expect("the check") {
                Answer::ChangeConfirmed(session, number, end) => {
                    self.service
                        .change_confirmed(session, number, end, &self.wake);
                    break;
                }
                other => others.push(other),
            }
        }
        for other in others {
            self.service.answers_tx.send(other).expect("the service");
        }
    }

    fn close_popup(&mut self) {
        self.ask(HubAsks {
            close_key_work: true,
            ..HubAsks::default()
        });
        self.until("the list", |state| state.slots != SlotsState::Loading);
    }

    /// 다른 계정으로 승인한다.
    fn sign_in_as_another(&mut self) {
        self.hub
            .stored(|stored| stored.account = Some(OTHER_ACCOUNT));
        let (_, address) = self.start();
        let page = self.hub.approve(address.expose());
        self.until("the end", |state| {
            matches!(state.sign_in, SignInState::Ended(_))
        });
        assert_eq!(page.join().expect("the browser"), "page-failed");
        self.hub.stored(|stored| stored.account = None);
    }
}

fn words(unsure: bool, same: bool, held: Option<HubHeldKey>) -> Option<HubConflict> {
    Some(HubConflict {
        unsure,
        same,
        held,
        ..HubConflict::default()
    })
}

/// 답을 잃은 뒤 Hub에 일어난 일.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    /// 잃은 요청이 늦게 적용됐다.
    Arrived,
    /// 그대로다.
    Nothing,
    /// 다른 기기가 칸만 바꿨다. 잃은 요청은 더는 적용될 수 없다.
    Slots,
    /// 다른 기기가 키 상태를 바꿨다. 그 앞에 적용됐는지는 알 수 없다.
    Keys,
    /// 키 상태는 그대로이고 칸 하나만 이 기기가 본 것보다 옛것이다.
    OlderSlot,
    /// 이 계정의 것이 모두 없어져 저장 칸을 막는다.
    Gone,
    Unread,
    Expired,
}

impl Then {
    fn happens(self, rig: &Rig, sent: usize) {
        match self {
            Self::Arrived => assert_eq!(rig.hub.arrives(KEYS, sent), 200),
            Self::Nothing => {}
            Self::Slots => rig
                .hub
                .stored(|stored| stored.other_saves(1, &document("newer", ""))),
            Self::Keys => rig.hub.stored(|stored| stored.other_sets_password(THEIRS)),
            Self::OlderSlot => rig.hub.stored(|stored| stored.slots[1].generation -= 1),
            Self::Gone => rig.hub.stored(|stored| {
                stored.key_state = None;
                stored.slots = Default::default();
            }),
            Self::Unread => rig.hub.refuse(OVERVIEW, 429, "{}"),
            Self::Expired => rig.hub.end_login(),
        }
    }
}

/// 새 키를 만드는 변경과 끄기, 모두 비우기를 다시 확인한 끝. 된 변경을 되지 않았다고 하지 않고, 되지 않은 변경의 키를 보이지
/// 않으며, 확인하느라 변경을 다시 보내지 않는다.
#[test]
fn each_end_of_a_change_that_was_not_known() {
    use Then::{Arrived, Expired, Gone, Keys, Nothing, OlderSlot, Slots, Unread};
    for (task, held) in [
        (KeyTask::Enable, Some(HubHeldKey::First)),
        (KeyTask::Recover, Some(HubHeldKey::Next)),
        (KeyTask::Disable, None),
        (KeyTask::StartOver, None),
    ] {
        for then in [
            Arrived, Nothing, Slots, Keys, OlderSlot, Gone, Unread, Expired,
        ] {
            let (mut rig, sent) = Rig::unsure(task);
            assert_eq!(rig.state().keys.unsure().expect("not known").held, held);
            then.happens(&rig, sent);
            let what = format!("{task:?} {then:?}");
            let before = rig.hub.count(KEYS);
            rig.confirm();
            assert_eq!(rig.hub.count(KEYS), before, "{what}: it is not sent again");

            let shown = (then == Arrived && held.is_some(), rig.key().is_some());
            assert_eq!(shown.0, shown.1, "{what}");
            let made = then == Arrived && task == KeyTask::StartOver;
            let told = if made {
                vec![HubEvent::AllCleared]
            } else {
                vec![]
            };
            assert_eq!(rig.events(), told, "{what}");
            let conflict = match then {
                Nothing | OlderSlot => words(true, true, held),
                Slots => words(false, false, None),
                Keys => words(true, false, None),
                Arrived | Gone | Unread | Expired => None,
            };
            assert_eq!(rig.state().conflict, conflict, "{what}");
            let holds = matches!(then, Nothing | OlderSlot | Gone | Unread | Expired);
            assert_eq!(rig.service.held.attempts.has_pending(), holds, "{what}");
            let asks = rig.state().keys.unsure().cloned();
            assert_eq!(asks.is_some(), matches!(then, Unread | Expired), "{what}");
            match then {
                Gone => assert!(rig.listed().snapshot.block().is_some(), "{what}"),
                OlderSlot => {
                    let listed = rig.listed();
                    let shape = &listed.snapshot.slots().expect("usable")[1].shape;
                    assert!(matches!(shape, SlotShape::Older), "{what}");
                }
                Unread => {
                    let reason = asks.expect("not known").change.reason();
                    assert_eq!(hub_reason(reason), HubReason::Busy);
                }
                Expired => {
                    assert_eq!(rig.state().login, LoginState::Expired { unsure: true });
                }
                _ => {}
            }
        }
    }
}

/// 새 복구 키를 들고 있으면 닫을 수 없다. 없으면 닫고 목록이 정한다. 그동안 저장 칸과 로그인을 바꾸는 일은 받지 않는다.
#[test]
fn what_cannot_be_dismissed_stays() {
    for (task, closes) in [(KeyTask::Enable, false), (KeyTask::StartOver, true)] {
        let (mut rig, _) = Rig::unsure(task);
        let listed = page_list(&rig);
        rig.ask_sign_out();
        rig.begin_clear(&listed, 1);
        rig.begin_keys(&listed, KeyInput::StartOver);
        assert_eq!(rig.state().sign_out, SignOutStep::Idle);
        assert!(rig.state().clearing.is_empty());
        assert!(rig.state().keys.unsure().is_some());
        rig.close_popup();
        assert_eq!(rig.state().keys.unsure().is_none(), closes, "{task:?}");
        assert!(rig.service.held.attempts.has_pending());
        let told = closes.then(|| words(true, true, None)).flatten();
        assert_eq!(rig.state().conflict, told);
    }
}

fn page_list(rig: &Rig) -> Listed {
    match &rig.state().slots {
        SlotsState::Loaded(listed) => listed.clone(),
        other => panic!("{other:?}"),
    }
}

/// 만료되면 그 계정으로만 다시 로그인한다. 다른 계정이면 받은 토큰을 돌려주고 저장 칸을 읽지 않으며, 같은 계정이면 토스트 없이
/// 바로 확인한다. 창을 닫았다 열어도 이어진다.
#[test]
fn an_expired_check_goes_on_only_with_its_account() {
    let (mut rig, sent) = Rig::unsure(KeyTask::Recover);
    rig.hub.end_login();
    rig.confirm();
    assert!(matches!(rig.state().login, LoginState::Expired { .. }));
    rig.hub.accept(OVERVIEW);
    rig.hub.accept(TOKEN);
    let (reads, revokes) = (rig.hub.count(OVERVIEW), rig.hub.count(REVOKE));
    rig.sign_in_as_another();
    assert_eq!(
        rig.state().sign_in,
        SignInState::Ended(SignInFailure::OtherAccount)
    );
    assert!(matches!(rig.state().login, LoginState::Expired { .. }));
    let end = Instant::now() + WAIT;
    while rig.hub.count(REVOKE) == revokes {
        assert!(Instant::now() < end, "the tokens were not given back");
        tasty_utils::time::sleep(Duration::from_millis(1));
    }
    assert_eq!(rig.hub.count(OVERVIEW), reads);
    assert!(rig.state().keys.unsure().is_some());

    rig.service.window_closed();
    assert_eq!(rig.state().sign_in, SignInState::Idle);
    rig.ask(HubAsks {
        open: true,
        ..HubAsks::default()
    });
    assert!(rig.state().keys.unsure().is_some());
    assert_eq!(rig.hub.arrives(KEYS, sent), 200);
    rig.sign_in();
    rig.confirmed();
    assert!(rig.key().is_some());
    assert_eq!(rig.events(), []);
    assert_eq!(rig.state().conflict, None);
}

/// 확인이 정한 변경의 팝업은 이어서 목록을 읽지 못해도 닫힌다.
#[test]
fn a_settled_check_closes_its_popup_before_the_list() {
    let (mut rig, sent) = Rig::unsure(KeyTask::Enable);
    assert_eq!(rig.hub.arrives(KEYS, sent), 200);
    rig.ask(HubAsks {
        confirm_change: true,
        ..HubAsks::default()
    });
    rig.check_answered();
    assert_eq!(rig.state().keys.step, KeyStep::Idle);
    assert_eq!(rig.state().slots, SlotsState::Loading);
    rig.fail_the_read(ReadError::KeyStore(denied()));
    assert_eq!(rig.state().keys.step, KeyStep::Idle);
    assert!(rig.key().is_some());
}

/// 확인하는 동안 온 목록이 팝업을 닫고 새 작업을 시작했으면, 늦게 온 확인의 답은 그 작업을 그만두지 않는다.
#[test]
fn a_late_check_does_not_end_the_next_work() {
    for arrived in [false, true] {
        let (mut rig, sent) = Rig::unsure(KeyTask::Enable);
        let SlotsState::Loaded(listed) = rig.state().slots.clone() else {
            panic!("{:?}", rig.state().slots);
        };
        if arrived {
            assert_eq!(rig.hub.arrives(KEYS, sent), 200);
        }
        let (checking, checked) = rig.hub.hold(OVERVIEW);
        rig.ask(HubAsks {
            confirm_change: true,
            ..HubAsks::default()
        });
        checking.recv_timeout(WAIT).expect("the check");
        // 확인보다 먼저 맡긴 읽기의 답이다. 아직 적용되지 않은 변경은 계속 든다.
        rig.service.reads += 1;
        let read = Answer::Read(rig.service.reads, Ok(listed.snapshot));
        rig.answer(read);
        assert_eq!(rig.state().keys.step, KeyStep::Idle);
        assert!(rig.service.held.attempts.has_pending());

        let listed = rig.listed();
        rig.begin_keys(&listed, KeyInput::Enable(new(NEXT)));
        let started = rig.state().keys.step.clone();
        assert!(rig.state().keys.is_working());
        drop(checked);
        rig.check_answered();
        assert_eq!(rig.state().keys.step, started, "{arrived}");
        assert_eq!(rig.key().is_some(), arrived);
        rig.until("the next work", |state| {
            !state.keys.is_working() && state.slots != SlotsState::Loading
        });
        assert!(rig.key().is_some(), "{arrived}");
        // 앞 변경이 먼저 됐으면 새 변경은 그 위에 보낼 수 없다.
        let conflict = rig.state().conflict;
        assert_eq!(conflict.is_some(), arrived, "{conflict:?}");
    }
}

/// 확인하지 못한 채 끄면 다음 실행이 잃은 키를 알린다. 되지 않은 변경이면 알리지 않는다.
#[test]
fn a_key_that_was_not_confirmed_is_told_by_the_next_run() {
    for arrived in [false, true] {
        let (mut rig, sent) = Rig::unsure(KeyTask::Recover);
        if arrived {
            assert_eq!(rig.hub.arrives(KEYS, sent), 200);
        }
        rig.restart();
        rig.open();
        rig.listed();
        assert_eq!(rig.state().keys.unsure(), None);
        assert_eq!(rig.state().keys.gone, arrived);
        assert_eq!(rig.key(), None);
    }
}

/// 복구 키로 새 암호를 정하면 새 복구 키가 나온다. 그사이 키가 바뀌었으면 보내지 않는다.
#[test]
fn a_recovery_key_sets_a_new_password() {
    let (mut rig, listed, key) = Rig::with_recovery_key();
    let input = || KeyInput::Recover {
        recovery_key: key.clone(),
        new: new(NEXT),
    };
    rig.run_keys(&listed, input());
    let made = rig.key().expect("a new key");
    let text = |key: &RecoveryKey| key.to_text().to_string();
    assert_ne!(text(made.recovery_key().expect("a key")), text(&key));
    rig.hub.stored(|stored| stored.unlock(NEXT));

    // 앞의 복구 키로는 더 열 수 없다.
    let sent = rig.hub.count(KEYS);
    let listed = rig.listed();
    assert!(!listed.snapshot.opens_with(&key));
    rig.run_keys(&listed, input());
    assert!(matches!(
        &rig.state().keys.step,
        KeyStep::Told {
            told: KeyTold::Wrong,
            ..
        }
    ));
    assert_eq!(rig.hub.count(KEYS), sent);
}

/// 모두 비우면 암호까지 꺼지고 성공을 알린다. 키 정보를 읽을 수 없어도 할 수 있다. 확인한 뒤 다른 기기가 바꿨으면 비우지 않는다.
#[test]
fn emptying_everything_is_bound_to_what_was_shown() {
    for unreadable in [false, true] {
        for changed in [false, true] {
            let (mut rig, mut listed, _) = Rig::with_recovery_key();
            if unreadable {
                let bad = serde_json::json!({ "v": 1, "mode": "other", "key_epoch": 2 });
                rig.hub.stored(|stored| stored.key_state = Some(bad));
                listed = rig.read_again();
                assert!(listed.snapshot.block().is_some());
            }
            if changed {
                rig.hub
                    .stored(|stored| stored.set(1, Some(b"theirs".to_vec())));
            }
            rig.events();
            rig.run_keys(&listed, KeyInput::StartOver);
            let what = format!("{unreadable} {changed}");
            let kept = rig.hub.stored(|stored| stored.slots[1].payload.clone());
            assert_eq!(kept.is_some(), changed, "{what}");
            if changed {
                assert_eq!(rig.events(), [], "{what}");
                // 읽을 수 없는 화면은 까닭을 스스로 말한다.
                let told = (!unreadable).then(|| words(false, false, None)).flatten();
                assert_eq!(rig.state().conflict, told, "{what}");
            } else {
                assert_eq!(rig.events(), [HubEvent::AllCleared], "{what}");
                let now = rig.listed().snapshot;
                assert_eq!(now.sharing(), Some(Sharing::Plain));
                assert_eq!(now.reported_mode(), Some(Mode::Plain));
            }
            assert_eq!(rig.key(), None, "{what}");
        }
    }
}

/// 비우지 못한 것이 확실하면 팝업에 까닭을 남긴다.
#[test]
fn an_emptying_that_failed_stays_in_its_popup() {
    let (mut rig, listed, _) = Rig::with_recovery_key();
    rig.hub.refuse(KEYS, 429, "{}");
    rig.events();
    rig.run_keys(&listed, KeyInput::StartOver);
    let KeyStep::Told { told, work, .. } = &rig.state().keys.step else {
        panic!("{:?}", rig.state().keys.step);
    };
    assert_eq!(*work, KeyWork::Task(KeyTask::StartOver));
    let busy = KeyTold::Failed {
        reason: Some(HubReason::Busy),
        cleared: false,
    };
    assert_eq!(*told, busy);
    assert_eq!(rig.events(), []);
}

/// 비운 뒤 읽지 못하면 같은 팝업에 까닭과 남은 칸을 두고, 다시 누르면 이어 간다. 멈춘 사이 다른 기기가 저장한 칸은 남긴다.
#[test]
fn a_stopped_clearing_goes_on_from_its_popup() {
    for saved in [false, true] {
        let (mut rig, _) = filled();
        rig.hub
            .stored(|stored| stored.set(0, Some(b"broken".to_vec())));
        let listed = rig.read_again();
        rig.run_keys(&listed, KeyInput::Enable(new(FIRST)));
        if saved {
            rig.hub.refuse(CLEAR_1, 503, "{}");
        }
        rig.hub.refuse(OVERVIEW, 503, "{}");
        let clean = |rig: &mut Rig| {
            rig.ask(HubAsks {
                clean_slots: true,
                ..HubAsks::default()
            });
            rig.until("the clearing", |state| {
                !state.keys.is_working() && state.slots != SlotsState::Loading
            });
        };
        clean(&mut rig);
        let again = match &rig.state().keys.step {
            KeyStep::Damaged { slots, failure, .. } => {
                assert_eq!(slots.iter().map(|slot| slot.n).collect::<Vec<_>>(), [1]);
                assert_eq!(*failure, Some(HubReason::Server));
                None
            }
            // 비울 칸이 남지 않았으면 하려던 작업의 실패다.
            KeyStep::Told { told, listed, .. } => {
                let failed = KeyTold::Failed {
                    reason: Some(HubReason::Server),
                    cleared: true,
                };
                assert_eq!(*told, failed);
                Some(listed.clone())
            }
            other => panic!("{other:?}"),
        };
        assert_eq!(again.is_none(), saved);
        assert_eq!(rig.hub.count(KEYS), 0);

        rig.hub.accept(OVERVIEW);
        rig.hub.accept(CLEAR_1);
        if saved {
            rig.hub
                .stored(|stored| stored.other_saves(0, &document("theirs", "")));
        }
        match again {
            Some(listed) => rig.run_keys(&listed, KeyInput::Enable(new(FIRST))),
            None => clean(&mut rig),
        }
        assert!(rig.key().is_some(), "{:?}", rig.state().keys.step);
        let kept = rig.hub.stored(|stored| stored.slots[0].payload.is_some());
        assert_eq!(kept, saved);
    }
}

/// 적은 복구 키는 맡기는 부탁과 상태의 `Debug`에 없다.
#[test]
fn a_typed_recovery_key_stays_out_of_debug() {
    let (mut rig, listed, key) = Rig::with_recovery_key();
    let asks = HubAsks {
        key: Some(KeyAsk {
            listed: listed.clone(),
            input: KeyInput::Recover {
                recovery_key: key.clone(),
                new: new(NEXT),
            },
        }),
        ..HubAsks::default()
    };
    let mut out = format!("{asks:?}");
    rig.hub.refuse(OVERVIEW, 503, "{}");
    rig.lose(
        &listed,
        KeyInput::Recover {
            recovery_key: key.clone(),
            new: new(NEXT),
        },
    );
    out += &format!("{:?}", rig.state());
    let text = key.to_text().to_string();
    for secret in [text.as_str(), &text.replace('-', ""), NEXT, FIRST] {
        assert!(!out.contains(secret));
    }
    for word in ["Recover", "Unsure", "PendingChange"] {
        assert!(out.contains(word), "{word}: {out}");
    }
}

/// 확인하는 중에 새로 읽은 상태로 이미 키를 보였고 간직했다고 했으면, 뒤에 온 확인의 답이 그 키를 또 보이지 않는다.
#[test]
fn a_key_that_was_kept_during_the_check_is_not_shown_again() {
    let (mut rig, sent) = Rig::unsure(KeyTask::Enable);
    assert_eq!(rig.hub.arrives(KEYS, sent), 200);
    let login = rig.service.login.clone().expect("a login");
    let (sender, read) = std::sync::mpsc::channel();
    login.read(Vec::new(), move |result| drop(sender.send(result)));
    let read = read.recv_timeout(WAIT).expect("an answer");
    let (checking, check) = rig.hub.hold(OVERVIEW);
    rig.ask(HubAsks {
        confirm_change: true,
        ..HubAsks::default()
    });
    checking.recv_timeout(WAIT).expect("the check");
    rig.service.reads += 1;
    rig.answer(Answer::Read(rig.service.reads, read));
    let key = rig.key().expect("it is shown at once");
    assert_eq!(rig.state().keys.step, KeyStep::Idle);
    rig.ask(HubAsks {
        key_done: Some(key),
        ..HubAsks::default()
    });
    drop(check);
    let listed = rig.listed();
    assert_eq!(listed.snapshot.sharing(), Some(Sharing::Encrypted));
    assert_eq!((rig.key(), rig.state().conflict), (None, None));
    assert!(!rig.service.held.attempts.has_pending());
}
