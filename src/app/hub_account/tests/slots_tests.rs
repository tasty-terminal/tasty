//! 저장 칸 읽기, 만료, 기기 이름, 알릴 일.

use tasty_hub_account::{Reason, SlotShape};

use super::fake::{ACCOUNT, OVERVIEW};
use super::stored::{NAME, document};
use super::*;

impl Rig {
    pub(crate) fn listed(&mut self) -> Listed {
        self.until("the slots", |state| {
            !matches!(state.slots, SlotsState::Unread | SlotsState::Loading)
        });
        let listed = match &self.state().slots {
            SlotsState::Loaded(listed) => listed.clone(),
            other => panic!("{other:?}"),
        };
        self.shown = Some(listed.snapshot.mark());
        listed
    }

    fn refresh(&mut self) {
        self.ask(HubAsks {
            refresh: true,
            ..HubAsks::default()
        });
    }

    fn set_device_name(&mut self, name: &str) {
        self.ask(HubAsks {
            device_name: Some(name.to_owned().into()),
            ..HubAsks::default()
        });
        self.until_idle();
    }

    /// 맡긴 기기 이름의 답을 거둔다.
    fn until_idle(&mut self) {
        let end = Instant::now() + WAIT;
        while self.service.naming.is_some() {
            assert!(Instant::now() < end, "the device name was not answered");
            tasty_utils::time::sleep(Duration::from_millis(1));
            self.service.poll(&self.wake);
        }
    }
}

/// 로그인하면 목록과 계정의 이름을 읽고, 새로 고치면 처음부터 다시 읽는다.
#[test]
fn the_slots_are_read_after_signing_in_and_when_refreshed() {
    let mut rig = Rig::new();
    rig.hub
        .stored(|stored| stored.other_saves(1, &document("work", "")));
    rig.open();
    assert_eq!(rig.state().slots, SlotsState::Unread);
    assert_eq!(rig.hub.count(OVERVIEW), 0);
    rig.sign_in();
    assert_eq!(rig.events(), [HubEvent::SignedIn]);
    let first = rig.listed();
    assert_eq!(first.snapshot.account_id().to_string(), ACCOUNT);
    let slots = first.snapshot.slots().expect("usable");
    assert!(matches!(slots[0].shape, SlotShape::Empty));
    assert!(matches!(slots[1].shape, SlotShape::Open(_)));
    let profile = rig.state().profile.clone().expect("a profile");
    assert_eq!(profile.display_name.as_deref(), Some(NAME));
    // 이름은 상태를 찍어도 나오지 않는다.
    let printed = format!("{:?}", rig.state());
    assert_eq!(printed.matches(NAME).count(), 0);
    assert!(printed.contains("Github"));

    rig.refresh();
    assert_eq!(rig.state().slots, SlotsState::Loading);
    assert_eq!(rig.state().profile, Some(profile), "it stays while loading");
    let second = rig.listed();
    assert_ne!(first, second, "another read is another list");
    assert_eq!(rig.hub.count(OVERVIEW), 2);
    // 새 창이 페이지를 열면 다시 읽는다. 다른 기기가 바꿨을 수 있다.
    rig.service.window_closed();
    rig.open();
    assert_eq!(rig.state().slots, SlotsState::Loading);
    rig.listed();
    assert_eq!(rig.hub.count(OVERVIEW), 3);
}

#[test]
fn why_the_slots_could_not_be_read_is_told_and_they_can_be_read_again() {
    let mut rig = Rig::signed_in();
    rig.listed();
    let profile = rig.state().profile.clone();
    for (status, reason) in [(429, Reason::Busy), (500, Reason::Server)] {
        rig.hub.refuse(OVERVIEW, status, "{}");
        rig.refresh();
        rig.until("the failure", |state| state.slots != SlotsState::Loading);
        assert_eq!(rig.state().slots, SlotsState::Failed(reason));
        assert_eq!(rig.state().login, stored());
        assert_eq!(rig.state().profile, profile);
    }
    rig.hub.accept(OVERVIEW);
    // 답을 잃은 읽기는 스스로 다시 하지 않는다.
    rig.hub.cut(OVERVIEW, true);
    rig.refresh();
    rig.until("the failure", |state| state.slots != SlotsState::Loading);
    assert_eq!(rig.state().slots, SlotsState::Failed(Reason::Server));
    rig.refresh();
    rig.listed();
}

/// 먼저 맡긴 읽기의 답은 뒤의 읽기가 시작된 뒤에는 버린다.
#[test]
fn only_the_last_read_counts() {
    let mut rig = Rig::signed_in();
    let listed = rig.listed();
    rig.refresh();
    let current = rig.service.reads;
    rig.answer(Answer::Read(current - 1, Ok(listed.snapshot.clone())));
    assert_eq!(rig.state().slots, SlotsState::Loading);
    rig.answer(Answer::Read(current, Ok(listed.snapshot)));
    assert!(matches!(rig.state().slots, SlotsState::Loaded(_)));
}

/// 답을 붙잡은 채 로그아웃하면 늦게 온 목록은 버린다. 로그아웃하지 않으면 목록이 나온다.
#[test]
fn slots_that_come_after_signing_out_are_dropped() {
    for signs_out in [true, false] {
        let mut rig = Rig::signed_in();
        rig.listed();
        // 앞 읽기에 딸린 답을 먼저 거둔다. 남으면 아래에서 기다리는 답으로 잘못 센다.
        rig.record_told();
        let (held, release) = rig.hub.hold(OVERVIEW);
        rig.refresh();
        held.recv_timeout(WAIT).expect("the request");
        rig.events();
        if signs_out {
            rig.sign_out();
            assert_eq!(rig.state().profile, None);
        }
        let before = rig.wakes.load(Ordering::SeqCst);
        drop(release);
        rig.wait_for_wake(before);
        rig.service.poll(&rig.wake);
        let loaded = matches!(rig.state().slots, SlotsState::Loaded(_));
        assert_eq!(loaded, !signs_out);
        assert_eq!(rig.events(), []);
    }
}

/// 만료는 다음 로그인까지 남고, 창을 닫았다 열어도 보통의 로그아웃으로 바뀌지 않는다.
#[test]
fn an_expired_login_is_told_until_the_next_sign_in() {
    let mut rig = Rig::signed_in();
    rig.listed();
    rig.hub.end_login();
    rig.refresh();
    let expired = LoginState::Expired { unsure: false };
    rig.until("the end of the login", |state| {
        state.slots != SlotsState::Loading
    });
    assert_eq!(rig.state().login, expired);
    assert_eq!(rig.state().slots, SlotsState::Unread);
    assert_eq!(rig.state().profile, None);
    rig.service.window_closed();
    rig.open();
    assert_eq!(rig.state().login, expired);
    rig.ask_sign_out();
    assert_eq!(rig.state().sign_out, SignOutStep::Idle);
    rig.hub.accept(TOKEN);
    rig.hub.accept(OVERVIEW);
    rig.sign_in();
    rig.listed();
}

/// 데이터 키만 지워진 채 로그인이 남았으면 앞의 목록은 쓸 수 없다.
#[test]
fn the_slots_are_read_again_after_a_sign_out_that_deleted_only_the_key() {
    let mut rig = Rig::signed_in();
    rig.listed();
    rig.events();
    rig.answer(Answer::SignOut(SignOutEnd::LoginKept {
        error: denied(),
        record: RecordWrite::Written,
    }));
    assert_eq!(rig.state().slots, SlotsState::Loading);
    assert_eq!(rig.events(), [HubEvent::SignOutFailed]);
    rig.answer(Answer::SignOut(SignOutEnd::KeyKept(denied())));
    assert_eq!(rig.events(), [HubEvent::SignOutFailed]);
}

/// 키 저장소의 거부는 칸이 암호로 잠긴 것이나 Hub의 실패와 다르다.
#[test]
fn a_key_store_that_refuses_is_not_a_failure_of_the_hub() {
    let mut rig = Rig::signed_in();
    rig.listed();
    rig.refresh();
    let number = rig.service.reads;
    rig.answer(Answer::Read(number, Err(ReadError::KeyStore(denied()))));
    assert_eq!(rig.state().slots, SlotsState::KeyStore(denied()));
    // 버려진 읽기도 끝난 것이다. 기다리는 채로 남지 않는다.
    rig.refresh();
    let number = rig.service.reads;
    rig.answer(Answer::Read(number, Err(ReadError::Dropped)));
    assert_eq!(rig.state().slots, SlotsState::Failed(Reason::Server));
}

#[test]
fn the_device_name_is_kept_on_this_computer() {
    let mut rig = Rig::signed_in();
    rig.listed();
    rig.events();
    rig.set_device_name("  my desk ");
    assert_eq!(&*rig.state().device_name, "my desk");
    assert_eq!(rig.events(), [HubEvent::DeviceSaved]);
    // 쓸 수 없는 이름은 바꾸지 않는다.
    rig.set_device_name("my\tdesk");
    assert_eq!(&*rig.state().device_name, "my desk");
    assert_eq!(rig.events(), []);
    rig.restart();
    assert_eq!(&*rig.state().device_name, "");
    rig.open();
    assert_eq!(&*rig.state().device_name, "my desk");
    rig.listed();
    rig.set_device_name("");
    assert_eq!(&*rig.state().device_name, "");
    assert_eq!(rig.events(), [HubEvent::DeviceSaved]);
}

/// 기록 파일에 쓰지 못했으면 저장했다고 알리지 않는다.
#[test]
fn a_device_name_that_was_not_written_is_not_told_as_saved() {
    let mut rig = Rig::signed_in();
    rig.listed();
    rig.events();
    rig.record_cannot_be_written();
    let close = || HubAsks {
        close_record_notice: true,
        ..HubAsks::default()
    };
    for (times, name) in [(1, "desk"), (2, "lamp")] {
        rig.set_device_name(name);
        rig.until("the name", |state| state.names_unsaved == times);
        assert_eq!(&*rig.state().device_name, name);
        // 앞서 닫았어도 다시 알린다.
        assert!(rig.state().record_unsaved.is_some());
        rig.record_told();
        assert!(rig.state().record_unsaved.is_some());
        rig.ask(close());
        assert_eq!(rig.state().record_unsaved, None);
        // 사용자가 정하지 않은 쓰기는 닫은 알림을 다시 보이지 않는다.
        rig.refresh();
        rig.listed();
        rig.record_told();
        assert_eq!(rig.state().record_unsaved, None);
    }
    assert_eq!(rig.events(), []);
}

/// 로그인이 메모리에만 있어도 이름을 파일에 썼으면 실패가 아니다.
#[test]
fn a_name_is_saved_even_while_the_login_is_not() {
    let mut rig = Rig::new();
    rig.open();
    rig.record_cannot_be_written();
    rig.sign_in();
    rig.listed();
    let in_memory = |state: &HubAccountState| {
        matches!(
            &state.login,
            LoginState::SignedIn {
                storage: Storage::MemoryNoRecord(_)
            }
        )
    };
    assert!(in_memory(rig.state()), "{:?}", rig.state());
    rig.ask(HubAsks {
        close_record_notice: true,
        ..HubAsks::default()
    });
    std::fs::remove_dir(rig.record()).expect("remove the folder");
    rig.events();
    rig.set_device_name("desk");
    rig.until("the name", |state| &*state.device_name == "desk");
    assert_eq!(rig.events(), [HubEvent::DeviceSaved]);
    assert_eq!(rig.state().names_unsaved, 0);
}

#[test]
fn the_browser_can_be_opened_again_after_it_answered() {
    let mut rig = Rig::new();
    rig.open();
    let again = || HubAsks {
        open_browser_again: true,
        ..HubAsks::default()
    };
    assert_eq!(rig.ask(again()), None, "nothing waits");
    let (number, address) = rig.start();
    assert_eq!(rig.ask(again()), None, "it is still being opened");
    for opened in [false, true] {
        rig.service.browser_answered(number, opened);
        assert_eq!(rig.ask(again()), Some((number, address.clone())));
        let waiting = SignInState::Waiting {
            address: address.clone(),
            browser: BrowserStep::Opening,
        };
        assert_eq!(rig.state().sign_in, waiting);
    }
}

/// 끊지 못한 연결과 남은 항목이 함께 있으면 연결만 토스트로 알린다. 남은 것이 없으면 알리지 않는다.
#[test]
fn a_sign_out_tells_one_thing_that_was_left() {
    for (link, items, told) in [
        (HubLink::Ended, false, vec![]),
        (HubLink::MayRemain, false, vec![HubEvent::LinkLeft]),
        (HubLink::Ended, true, vec![HubEvent::ItemsLeft]),
        (HubLink::MayRemain, true, vec![HubEvent::LinkLeft]),
    ] {
        let mut rig = Rig::signed_in();
        rig.listed();
        rig.events();
        rig.answer(Answer::SignOut(SignOutEnd::SignedOut {
            items_left: items.then(|| (LeftItems::default(), unavailable())),
            record: RecordWrite::Written,
            link,
        }));
        assert_eq!(rig.events(), told);
    }
}

/// 페이지에 알림이 보이는 일은 그 페이지에서 토스트로 되풀이하지 않는다.
#[test]
fn a_toast_points_at_the_page_only_from_elsewhere() {
    use crate::adapters::ui::ToastKind;
    for event in [
        HubEvent::SignedIn,
        HubEvent::DeviceSaved,
        HubEvent::Forgotten,
    ] {
        let toast = event.toast(true).expect("a toast");
        assert_eq!(toast.1, ToastKind::Success);
        assert_eq!(event.toast(false), Some(toast));
    }
    for (event, kind) in [
        (HubEvent::LinkLeft, ToastKind::Warning),
        (HubEvent::ItemsLeft, ToastKind::Warning),
        (HubEvent::SignOutFailed, ToastKind::Error),
    ] {
        assert_eq!(event.toast(true), None);
        let (words, shown) = event.toast(false).expect("a toast");
        assert_eq!(shown, kind);
        assert!(words.contains(crate::i18n::t("settings.hub.l2")), "{words}");
    }
}

/// 기록을 쓰지 못해 메모리에만 있는 로그인의 경고는 다른 기록의 결과로 사라지지 않는다. 닫거나 로그아웃하면 사라진다.
#[test]
fn a_login_that_is_only_in_memory_keeps_its_warning() {
    for close in [false, true] {
        let mut rig = Rig::new();
        rig.open();
        if rig.record().exists() {
            std::fs::remove_file(rig.record()).expect("remove");
        }
        std::fs::create_dir(rig.record()).expect("a folder in its place");
        rig.sign_in();
        rig.listed();
        rig.record_told();
        let told = rig.state().record_unsaved.clone();
        assert!(told.is_some(), "{:?}", rig.state());
        if close {
            rig.ask(HubAsks {
                close_record_notice: true,
                ..HubAsks::default()
            });
        }
        let expected = told.filter(|_| !close);
        let session = rig.state().session;
        let end = tasty_hub_account::Finished {
            end: tasty_hub_account::ClearEnd::Cleared {
                record: RecordWrite::Written,
            },
            read_again: false,
        };
        rig.answer(Answer::Cleared(session, rig.clearing(), end));
        assert_eq!(rig.state().record_unsaved, expected, "after a clear");
        rig.record_told();
        assert_eq!(rig.state().record_unsaved, expected, "after the record");
        rig.refresh();
        rig.listed();
        rig.record_told();
        assert_eq!(rig.state().record_unsaved, expected, "after a read");
        rig.sign_out();
        rig.record_told();
        assert_eq!(rig.state().record_unsaved, None);
    }
}

/// 다시 열 때 남은 것이 달라졌으면 그 알림은 아직 본 것이 아니다.
#[test]
fn a_changed_notice_about_items_is_not_seen_yet() {
    for (left, stays) in [
        (
            LeftItems {
                login: true,
                key: true,
                key_unmarked: false,
            },
            false,
        ),
        (
            LeftItems {
                login: false,
                key: true,
                key_unmarked: false,
            },
            true,
        ),
    ] {
        let mut rig = Rig::new();
        rig.open();
        rig.service.state.notices.items_left = Some(ItemsLeft {
            items: LeftItems {
                login: true,
                key: true,
                key_unmarked: false,
            },
            ..nothing_left()
        });
        rig.saw();
        rig.answer(Answer::Opened(
            AccountOpened::SignedOut {
                key_store: None,
                left,
                record: RecordWrite::Written,
            },
            None,
        ));
        rig.service.window_closed();
        assert_eq!(rig.state().notices.items_left.is_some(), stays);
    }
}
