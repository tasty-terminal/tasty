//! 암호의 팝업과 새 복구 키의 팝업이 떠 있는 동안 계정이나 로그인이 달라진 때.

use tasty_hub_account::{ChangeEnd, ReadError, Sharing};
use tasty_ui_widgets::HubConflict;

use super::passphrase_tests::{LONG, WAIT, encrypted, locked};
use super::*;
use crate::app::hub_account::tests::key_tests::{FIRST, KEYS, new};
use crate::app::hub_account::tests::stored::Stored;
use crate::app::hub_account::{HubAsks, KeyInput, KeyStep, SlotsState};
use crate::i18n::t_fmt;

const CLEAR: &str = "DELETE /api/v1/me/settings/slots/1";
const NEXT: &str = "PASS-window-next";

fn untouched() -> Option<HubConflict> {
    Some(HubConflict {
        untouched: true,
        ..HubConflict::default()
    })
}

impl Page {
    /// 팝업 아래의 페이지가 목록을 새로 읽는다.
    fn reads(&mut self) {
        self.window.st.hub.asks.refresh = true;
        self.turn();
        self.settled();
        self.window.draw();
    }

    fn turns_on(&mut self) {
        self.press("settings.hub.pw_turn_on");
        self.write_new(LONG);
        self.press("settings.hub.on_confirm");
        self.worked();
        assert!(self.shows_a_key());
    }

    fn expires(&mut self) {
        self.rig.expire();
        self.show();
        self.window.draw();
    }
}

/// 비우기가 끝나 목록을 새로 읽어도 적던 암호가 남고, 누르면 그 목록으로 한 번 보낸다.
#[test]
fn what_was_typed_stays_while_a_slot_is_cleared() {
    let mut page = encrypted();
    let sent = page.rig.hub.count(KEYS);
    let listed = page::listed(page.rig.state()).expect("a list").clone();
    let (held, release) = page.rig.hub.hold(CLEAR);
    page.rig.begin_clear(&listed, 1);
    held.recv_timeout(WAIT).expect("the request");
    page.show();
    page.press("settings.hub.pw_change");
    page.write("settings.hub.pw_current", FIRST);
    page.write_new(LONG);
    drop(release);
    page.until("the slot", |state| state.clearing.is_empty());
    page.settled();
    assert_ne!(page::listed(page.rig.state()), Some(&listed));
    assert!(page.asks() && page.rig.hub.count(KEYS) == sent);
    page.press("settings.hub.change_confirm");
    page.worked();
    assert!(page.shows_a_key());
    assert_eq!(page.rig.hub.count(KEYS), sent + 1);
    assert_eq!(page.rig.state().conflict, None);
}

/// 첫 저장이 키 상태를 만들어도 암호는 여전히 꺼져 있다.
#[test]
fn what_was_typed_stays_while_the_first_slot_is_saved() {
    let mut page = Page::open(Rig::signed_in());
    page.settled();
    assert_eq!(page.sharing(), Some(Sharing::Unused));
    page.press("settings.hub.pw_turn_on");
    page.write_new(LONG);
    let work = document("work", "");
    page.rig.hub.stored(|stored| stored.other_saves(0, &work));
    page.reads();
    assert_eq!(page.sharing(), Some(Sharing::Plain));
    assert!(page.asks());
    page.press("settings.hub.on_confirm");
    page.worked();
    assert!(page.shows_a_key());
    assert_eq!(page.rig.hub.count(KEYS), 1);
}

/// 다른 기기가 암호를 바꾸면 팝업을 닫고 제목만 있는 알림을 둔다. 이 컴퓨터의 앞선 변경이 적용된 것이면 알림 없이 그 키를
/// 보인다.
#[test]
fn a_change_from_elsewhere_closes_the_popup_and_is_told() {
    for own in [false, true] {
        let mut page = signed_in();
        if own {
            let listed = page::listed(page.rig.state()).expect("a list").clone();
            page.rig.lose(&listed, KeyInput::Enable(new(LONG)));
            page.show();
            // 알림이 암호 칸을 창 아래로 민다.
            page.window.scroll_down(120.0);
        }
        let sent = page.rig.hub.count(KEYS);
        page.press("settings.hub.pw_turn_on");
        page.write_new(NEXT);
        if own {
            assert_eq!(page.rig.hub.arrives(KEYS, 0), 200);
        } else {
            page.rig
                .hub
                .stored(|stored| stored.other_sets_password(LONG));
        }
        page.reads();
        page.turn();
        page.window.draw();
        assert_eq!((page.rig.hub.count(KEYS), page.toasts.len()), (sent, 0));
        if own {
            assert!(page.shows_a_key());
            assert_eq!(page.rig.state().conflict, None);
            continue;
        }
        assert!(!page.asks());
        assert_eq!(page.rig.state().conflict, untouched());
        assert!(page.shows("settings.hub.op_conflict"));
        assert!(!page.shows("settings.hub.op_conflict_desc"));
    }
}

/// 암호 입력은 키가 바뀌어도 여전히 잠겨 있으면 남아서 그렇다고 한다. 누른 뒤에 안 것도 같다.
#[test]
fn entering_the_passphrase_goes_on_with_the_key_that_changed() {
    let changed = "settings.hub.enter_changed";
    for pressed in [false, true] {
        let mut page = locked();
        page.press("settings.hub.save_here");
        page.write("settings.hub.password", NEXT);
        assert!(!page.shows(changed));
        page.rig
            .hub
            .stored(|stored| stored.other_sets_password(NEXT));
        if pressed {
            // 읽는 동안 눌러, 새 목록이 온 뒤에 견준다.
            page.window.st.hub.asks.refresh = true;
            page.turn();
            page.press("settings.hub.enter_confirm");
            page.worked();
            page.window.draw();
        } else {
            page.reads();
        }
        assert!(page.asks() && page.shows(changed), "{pressed}");
        assert_eq!(page.rig.state().conflict, None);
        page.press("settings.hub.enter_confirm");
        page.worked();
        assert_eq!(page.sharing(), Some(Sharing::Encrypted));
        assert!(!page.asks());
    }
}

/// 누른 뒤 꺼진 것을 알면 팝업을 닫고 제목만 둔다. 암호로 연 것이 아니므로 앞서 누른 저장으로 이어지지 않는다.
#[test]
fn entering_a_passphrase_that_was_turned_off_ends_on_the_page() {
    let mut page = locked();
    page.press("settings.hub.save_here");
    page.write("settings.hub.password", LONG);
    page.rig.hub.stored(Stored::other_turns_off);
    page.window.st.hub.asks.refresh = true;
    page.turn();
    page.press("settings.hub.enter_confirm");
    page.worked();
    page.turn();
    page.window.draw();
    assert!(!page.asks());
    assert!(!page.says(&t_fmt("settings.hub.save_screen", "3")));
    assert_eq!(page.sharing(), Some(Sharing::Plain));
    assert_eq!(page.rig.state().conflict, untouched());
    assert!(page.shows("settings.hub.op_conflict"));
}

/// 확정된 키는 로그인이 만료돼도 확인란까지 그대로 남고, 복사와 "완료"가 된다. 그 뒤의 포커스는 "다시 로그인"이다.
#[test]
fn a_confirmed_key_outlives_the_login() {
    let mut page = signed_in();
    page.turns_on();
    let key = page.rig.key().expect("a key");
    page.press("settings.hub.key_ack");
    page.expires();
    assert!(page.shows_a_key() && page.shows("settings.hub.expired"));
    page.press("settings.hub.key_copy");
    let copied = page.window.st.hub.take_copied();
    assert_eq!(copied, Some(Copied::RecoveryKey(key.clone())));
    page.rig.write_key_file(&key);
    page.show();
    page.enter("settings.hub.done");
    page.window.draw();
    assert!(!page.asks());
    assert_eq!(page.rig.key(), None);
    assert!(page.is_on("settings.hub.sign_in_again"));
}

/// 새 키는 목록을 다시 읽기 전에 그 자리에서 보이고, "완료" 뒤의 포커스는 팝업을 연 버튼으로 돌아간다.
#[test]
fn a_new_key_follows_its_popup_at_once() {
    let mut page = encrypted();
    page.enter_first("settings.hub.pw_new_key");
    page.write("settings.hub.pw_current", FIRST);
    let (sent, answer) = page.rig.hub.hold(KEYS);
    page.press("settings.hub.new_key_confirm");
    sent.recv_timeout(WAIT).expect("the request");
    let (held, release) = page.rig.hub.hold(OVERVIEW);
    drop(answer);
    page.until("the key", |state| state.keys.new_key.is_some());
    held.recv_timeout(WAIT).expect("the read");
    assert_eq!(page.rig.state().slots, SlotsState::Loading);
    assert!(page.shows_a_key());
    drop(release);
    page.settled();
    page.press("settings.hub.key_ack");
    page.enter("settings.hub.done");
    page.window.draw();
    assert!(!page.asks() && page.is_on_first("settings.hub.pw_new_key"));
}

/// 보이던 키는 다른 기기가 암호를 바꾸면 쓸 수 없으므로 팝업도 닫힌다.
#[test]
fn a_shown_key_goes_when_the_passphrase_changed_elsewhere() {
    let mut page = signed_in();
    page.turns_on();
    page.rig.hub.stored(|stored| {
        stored.unlock(LONG);
        stored.other_sets_password(NEXT);
    });
    page.reads();
    assert_eq!(page.rig.key(), None);
    assert!(!page.asks());
}

/// 만료된 뒤에 연 창은 확정된 키부터 보인다. 확정되지 않은 시도의 키는 다시 로그인할 때까지 보이지 않는다.
#[test]
fn a_reopened_window_starts_with_the_confirmed_key() {
    for confirmed in [true, false] {
        let mut page = signed_in();
        if confirmed {
            page.turns_on();
        } else {
            let listed = page::listed(page.rig.state()).expect("a list").clone();
            page.rig.lose(&listed, KeyInput::Enable(new(LONG)));
        }
        page.expires();
        let mut page = page.reopen();
        assert!(page.shows("settings.hub.expired"));
        assert_eq!(page.asks(), confirmed);
        if confirmed {
            assert!(page.shows_a_key());
            page.keep();
        } else {
            page.rig.hub.arrives(KEYS, 0);
            page.rig.sign_in();
            page.show();
            page.settled();
            page.window.draw();
            assert!(page.shows_a_key());
        }
    }
}

/// 확정한 바로 뒤에 읽지 못해도 다시 연 창에 키가 보인다. "완료" 뒤의 포커스는 "다시 시도"다. 읽는 중에는 기다린다.
#[test]
fn a_confirmed_key_is_shown_over_a_list_that_did_not_load() {
    let mut page = signed_in();
    page.press("settings.hub.pw_turn_on");
    page.write_new(LONG);
    page.rig.hub.refuse(OVERVIEW, 503, "{}");
    page.press("settings.hub.on_confirm");
    page.worked();
    assert!(page.shows_a_key());
    let mut page = page.reopen();
    assert!(matches!(page.rig.state().slots, SlotsState::Failed(_)));
    assert!(page.shows_a_key());
    page.press("settings.hub.key_ack");
    page.enter("settings.hub.done");
    page.window.draw();
    assert!(!page.asks() && page.is_on("settings.share.try_again"));

    let mut page = signed_in();
    page.turns_on();
    let (held, release) = page.rig.hub.hold(OVERVIEW);
    page.rig.ask(HubAsks {
        refresh: true,
        ..HubAsks::default()
    });
    held.recv_timeout(WAIT).expect("the request");
    let mut page = Page::open(page.rig);
    page.window.draw();
    assert!(!page.asks(), "a newer key may be found");
    drop(release);
    page.settled();
    assert!(page.shows_a_key());
}

/// 보내지 않고 멈춘 뒤 키 저장소가 막히면 팝업이 닫히고 페이지가 까닭을 말한다. 다른 까닭이면 팝업에 남는다.
#[test]
fn a_blocked_key_store_is_told_on_the_page() {
    for blocked in [true, false] {
        let mut page = signed_in();
        page.press("settings.hub.pw_turn_on");
        page.write_new(LONG);
        let (held, release) = page.rig.hub.hold(KEYS);
        page.rig.hub.refuse(KEYS, 400, "{}");
        page.press("settings.hub.on_confirm");
        held.recv_timeout(WAIT).expect("the request");
        page.rig
            .keys_end(ChangeEnd::NotSent { cleared: false }, true);
        drop(release);
        page.show();
        assert!(page.asks());
        let error = KeyError::Denied("the key store refused".to_owned());
        page.rig.fail_the_read(if blocked {
            ReadError::KeyStore(error)
        } else {
            ReadError::Dropped
        });
        page.show();
        page.window.draw();
        assert_eq!(page.asks(), !blocked);
        assert_eq!(page.shows("settings.hub.store_title"), blocked);
        assert_eq!(page.rig.state().keys.step == KeyStep::Idle, blocked);
    }
}

/// 창을 다시 열어 이어 보이는 팝업의 안내도 그때의 목록으로 정한다.
#[test]
fn a_resumed_popup_says_what_the_list_says() {
    let mut page = encrypted();
    page.rig.hub.stored(|stored| {
        stored.unlock(FIRST);
        stored.other_sets_password(NEXT);
    });
    page.reads();
    page.press("settings.hub.save_here");
    assert!(page.shows("settings.hub.enter_changed"));
    page.write("settings.hub.password", LONG);
    page.press("settings.hub.enter_confirm");
    // 그린 적이 없어 창을 닫아도 남는다.
    page.rig
        .until("the passphrase work", |state| !state.keys.is_working());
    let mut page = page.reopen();
    page.window.draw();
    assert!(page.asks() && page.shows("settings.hub.pw_wrong"));
    assert!(page.shows("settings.hub.enter_changed"));
}

/// 창을 닫은 사이 다른 기기가 암호를 바꿨으면, 다시 연 창은 앞의 시도가 본 목록과 견주어 팝업을 닫고 알린다.
#[test]
fn a_resumed_popup_closes_when_the_passphrase_changed_meanwhile() {
    let mut page = encrypted();
    page.press("settings.hub.pw_turn_off");
    page.write("settings.hub.pw_current", LONG);
    page.press("settings.hub.off_confirm");
    page.rig
        .until("the passphrase work", |state| !state.keys.is_working());
    page.rig.hub.stored(|stored| {
        stored.unlock(FIRST);
        stored.other_sets_password(NEXT);
    });
    let mut page = page.reopen();
    page.turn();
    page.window.draw();
    assert_eq!(page.sharing(), Some(Sharing::Locked));
    assert!(!page.asks());
    assert_eq!(page.rig.state().conflict, untouched());
    assert!(page.shows("settings.hub.op_conflict"));
}

/// 칸의 키를 저장하지 못했으면 키가 저장되거나 없어질 때까지 암호 영역이 그렇게 말한다. 로그인은 저장돼 있다.
#[test]
fn a_key_that_was_not_stored_is_told_until_it_is() {
    let line = "settings.hub.pw_key_unsaved";
    let refused = || Some(KeyError::Denied("the key store refused".to_owned()));
    let mut page = signed_in();
    page.rig.store.state().data_key_error = refused();
    page.turns_on();
    page.keep();
    page.reads();
    page.until("where the key is", |state| state.keys.storage.is_some());
    assert!(page.shows(line) && !page.shows("settings.hub.keystore"));
    let mut page = page.reopen();
    assert!(page.shows(line));
    page.expires();
    assert!(!page.shows(line));
    page.rig.sign_in();
    page.show();
    page.settled();
    page.until("where the key is", |state| state.keys.storage.is_some());
    assert!(page.shows(line));

    // 다른 기기가 키를 바꿨다. 새로 여는 키도 기억한다고 하지 않는다.
    page.rig.hub.stored(|stored| {
        stored.unlock(LONG);
        stored.other_sets_password(NEXT);
    });
    page.reads();
    assert!(!page.shows(line));
    page.press("settings.hub.save_here");
    assert!(page.shows("settings.hub.enter_changed"));
    assert!(!page.shows("settings.hub.enter_desc"));
    page.write("settings.hub.password", NEXT);
    page.press("settings.hub.enter_confirm");
    page.worked();
    let title = t_fmt("settings.hub.save_screen", "3");
    page.window.press_back(&title);
    page.turn();
    assert!(page.shows(line));

    page.rig.store.state().data_key_error = None;
    page.press("settings.hub.pw_new_key");
    page.write("settings.hub.pw_current", NEXT);
    page.press("settings.hub.new_key_confirm");
    page.worked();
    page.keep();
    page.until("the key store", |state| {
        state.keys.storage == Some(tasty_hub_account::Storage::System)
    });
    assert!(!page.shows(line) && page.shows("settings.hub.pw_on"));
}

/// 로그인과 키를 모두 저장하지 못했으면 두 줄이 함께 보인다. 암호를 끄면 키의 줄만 사라진다.
#[test]
fn both_lines_are_shown_when_neither_was_stored() {
    let (login, key) = ("settings.hub.keystore", "settings.hub.pw_key_unsaved");
    let mut rig = Rig::new();
    let refused = KeyError::Denied("the key store refused".to_owned());
    rig.store.state().set_error = Some(refused);
    rig.open();
    rig.sign_in();
    let mut page = Page::open(rig);
    page.settled();
    assert!(page.shows(login) && !page.shows(key));
    page.turns_on();
    page.keep();
    page.until("where the key is", |state| state.keys.storage.is_some());
    page.settled();
    assert!(page.shows(login) && page.shows(key));
    page.press("settings.hub.pw_turn_off");
    page.write("settings.hub.pw_current", LONG);
    page.press("settings.hub.off_confirm");
    page.worked();
    assert_eq!(page.sharing(), Some(Sharing::Plain));
    assert!(page.shows(login) && !page.shows(key));
}

/// 기록 파일 때문에 저장하지 못한 키도 같은 줄이다. 기록을 다시 쓰면 키가 저장되고 줄이 사라진다.
#[test]
fn a_key_held_back_by_the_record_is_told_until_the_record_is_written() {
    let line = "settings.hub.pw_key_unsaved";
    let mut page = signed_in();
    page.rig.record_cannot_be_written();
    page.turns_on();
    page.keep();
    page.until("where the key is", |state| state.keys.storage.is_some());
    page.settled();
    // 기록을 쓰지 못했다는 알림이 암호 영역을 창 아래로 민다.
    page.press("settings.hub.unsure_close");
    assert!(page.shows(line) && !page.shows("settings.hub.keystore"));
    std::fs::remove_dir(page.rig.record()).expect("the folder in its place");
    page.rig.ask(HubAsks {
        device_name: Some("desk".to_owned().into()),
        ..HubAsks::default()
    });
    page.until("the key store", |state| {
        state.keys.storage == Some(tasty_hub_account::Storage::System)
    });
    assert!(!page.shows(line) && page.shows("settings.hub.pw_on"));
}
