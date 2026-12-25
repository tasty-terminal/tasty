//! 복구 키로 이어지는 화면, 저장 칸 모두 비우기, 손상된 칸, 되었는지 모르는 변경의 팝업.

use tasty_hub_account::{KeyTask, ReadError, RecoveryKey, Sharing};

use super::passphrase_tests::{encrypted, locked};
use super::*;
use crate::app::hub_account::tests::fake::{OTHER_ACCOUNT, TOKEN};
use crate::app::hub_account::tests::key_tests::{FIRST, KEYS};
use crate::app::hub_account::{KeyStep, SlotsState};

const NEXT: &str = "PASS-window-66";
const CLEAR_1: &str = "DELETE /api/v1/me/settings/slots/1";

impl Page {
    /// 켠 암호의 복구 키를 아는 페이지.
    fn with_recovery_key() -> (Self, String) {
        let (rig, _, key) = Rig::with_recovery_key();
        let mut page = Self::open(rig);
        page.settled();
        page.toasts.clear();
        (page, key.to_text().to_string())
    }

    fn unsure(task: KeyTask) -> (Self, usize) {
        let (rig, sent) = Rig::unsure(task);
        rig.hub.refuse(OVERVIEW, 503, "{}");
        let mut page = Self::open(rig);
        page.settled();
        page.toasts.clear();
        assert!(page.asks_unsure());
        (page, sent)
    }

    fn asks_unsure(&mut self) -> bool {
        self.asks() && self.shows("settings.hub.unsure_title")
    }

    fn checked(&mut self) {
        self.until("the check", |state| {
            state.keys.unsure().is_none_or(|unsure| !unsure.checking)
                && !matches!(state.login, LoginState::Reading)
                && state.slots != SlotsState::Loading
        });
    }

    fn step(&self) -> &KeyStep {
        &self.rig.state().keys.step
    }
}

/// 잊은 암호는 복구 키로 새로 정한다. 틀린 키는 보내기 전에 그 자리에서 말하고, 뒤로 가도 적은 키는 남는다.
#[test]
fn a_forgotten_passphrase_is_replaced_with_the_recovery_key() {
    let (mut page, key) = Page::with_recovery_key();
    let (_, _, other) = Rig::with_recovery_key();
    page.press("settings.hub.pw_change");
    page.press("settings.hub.forgot");
    assert!(page.asks() && page.shows("settings.hub.recover_title"));
    page.write("settings.hub.recover_field", "not a key");
    page.press("settings.hub.next");
    assert!(page.shows("settings.hub.recover_typo"));
    page.press("settings.share.cancel");
    assert!(!page.asks());

    page.press("settings.hub.pw_change");
    page.press("settings.hub.forgot");
    assert!(!page.shows("settings.hub.recover_typo"), "a new popup");
    page.write("settings.hub.recover_field", &other.to_text());
    page.press("settings.hub.next");
    assert!(page.shows("settings.hub.recover_wrong"));
    page.key(egui::Key::Escape);

    page.press("settings.hub.pw_change");
    page.press("settings.hub.forgot");
    page.write("settings.hub.recover_field", &key);
    page.press("settings.hub.next");
    assert!(page.shows("settings.hub.recover_new_title"));
    page.press("settings.share.back");
    assert!(page.shows("settings.hub.recover_title"));
    page.press("settings.hub.next");
    assert!(page.shows("settings.hub.recover_new_title"), "it was kept");
    let sent = page.rig.hub.count(KEYS);
    page.write_new(NEXT);
    page.press("settings.hub.change_confirm");
    page.worked();
    assert_eq!(page.rig.hub.count(KEYS), sent + 1);
    assert!(page.shows_a_key() && page.says(t("settings.hub.key_old")));
    let made = page.rig.key().expect("a key");
    assert_ne!(
        made.recovery_key().map(|key| key.to_text().to_string()),
        Some(key)
    );
    page.keep();
    page.rig.hub.stored(|stored| stored.unlock(NEXT));
    assert_eq!(page.toasts, []);
}

/// 복구 키도 없으면 확인란을 켠 뒤에만 모두 비운다. 이 컴퓨터가 아직 칸을 열 수 있을 때만 먼저 받으라고 한다.
#[test]
fn everything_is_emptied_only_after_it_was_understood() {
    for open in [false, true] {
        let mut page = if open { encrypted() } else { locked() };
        page.press(match open {
            true => "settings.hub.pw_change",
            false => "settings.hub.pw_enter",
        });
        page.press("settings.hub.forgot");
        page.press("settings.hub.lost_both");
        assert!(page.asks() && page.shows("settings.hub.reset_title"));
        assert_eq!(page.shows("settings.hub.reset_readable"), open);
        let sent = page.rig.hub.count(KEYS);
        page.press("settings.hub.reset_confirm");
        assert_eq!(page.rig.hub.count(KEYS), sent);
        assert_eq!(*page.step(), KeyStep::Idle);
        page.rig.hub.refuse(KEYS, 429, "{}");
        page.press("settings.hub.reset_ack");
        page.press("settings.hub.reset_confirm");
        page.worked();
        assert!(page.asks() && page.shows("settings.hub.reset_failed"));
        assert_eq!(page.toasts, []);
        page.rig.hub.accept(KEYS);
        page.press("settings.hub.reset_confirm");
        page.worked();
        assert!(!page.asks());
        assert_eq!(page.sharing(), Some(Sharing::Plain));
        let empty = page
            .rig
            .hub
            .stored(|stored| stored.slots.iter().all(|slot| slot.payload.is_none()));
        assert!(empty);
        let done = (t("settings.hub.reset_done").to_owned(), ToastKind::Success);
        assert_eq!(page.toasts, [done]);
    }
}

/// 키 정보를 읽을 수 없는 페이지에서도 모두 비울 수 있다. 묻는 사이 칸이 바뀌면 질문을 거두고 보내지 않는다.
#[test]
fn an_unreadable_account_can_start_over_unless_it_changed() {
    for changed in [false, true] {
        let mut page = encrypted();
        let bad = serde_json::json!({ "v": 1, "mode": "other", "key_epoch": 2 });
        page.rig.hub.stored(|stored| stored.key_state = Some(bad));
        page.press("settings.hub.refresh");
        page.settled();
        page.press("settings.hub.start_over");
        assert!(page.asks() && page.shows("settings.hub.reset_title"));
        assert!(!page.shows("settings.hub.reset_readable"));
        page.press("settings.hub.reset_ack");
        let sent = page.rig.hub.count(KEYS);
        if changed {
            page.rig
                .hub
                .stored(|stored| stored.set(1, Some(b"theirs".to_vec())));
        }
        page.window.st.hub.asks.refresh = true;
        page.turn();
        page.settled();
        page.turn();
        page.window.draw();
        assert_eq!(page.asks(), !changed);
        // 읽을 수 없는 페이지가 까닭과 할 일을 말한다.
        assert_eq!(page.rig.state().conflict, None);
        if !changed {
            page.press("settings.hub.reset_confirm");
            page.worked();
            assert_eq!(page.toasts.len(), 1);
        }
        assert_eq!(page.rig.hub.count(KEYS) - sent, usize::from(!changed));
    }
}

/// 비우지 못했다고 말하는 동안 온 목록이 확인한 때와 다르거나 키 저장소가 막히면 팝업을 닫고, 확인을 새 목록으로 옮기지 않는다.
/// 그 밖의 까닭으로 읽지 못하면 남아 다시 누를 수 있다.
#[test]
fn a_failed_emptying_stays_only_for_what_was_shown() {
    #[derive(Debug, PartialEq)]
    enum Next {
        Same,
        SlotSaved,
        Offline,
        KeyStore,
    }
    for next in [Next::Same, Next::SlotSaved, Next::Offline, Next::KeyStore] {
        let mut page = encrypted();
        page.press("settings.hub.pw_change");
        page.press("settings.hub.forgot");
        page.press("settings.hub.lost_both");
        page.press("settings.hub.reset_ack");
        page.rig.hub.refuse(KEYS, 429, "{}");
        page.press("settings.hub.reset_confirm");
        page.worked();
        assert!(page.asks() && page.shows("settings.hub.reset_failed"));
        page.rig.hub.accept(KEYS);
        let sent = page.rig.hub.count(KEYS);
        if next == Next::SlotSaved {
            let theirs = Some(b"theirs".to_vec());
            page.rig.hub.stored(|stored| stored.set(1, theirs));
        }
        let (_held, release) = page.rig.hub.hold(OVERVIEW);
        page.window.st.hub.asks.refresh = true;
        page.turn();
        assert!(page.asks(), "while the list is read");
        match next {
            Next::Same | Next::SlotSaved => {}
            Next::Offline => page.rig.fail_the_read(ReadError::Dropped),
            Next::KeyStore => {
                let error = KeyError::Denied("the key store refused".to_owned());
                page.rig.fail_the_read(ReadError::KeyStore(error));
            }
        }
        drop(release);
        page.settled();
        // 닫으며 부탁한 것까지 앱에 넘긴다.
        page.turn();
        let stays = matches!(next, Next::Same | Next::Offline);
        assert_eq!(page.asks(), stays, "{next:?}");
        assert_eq!(page.says("the key store refused"), next == Next::KeyStore);
        assert_eq!(page.rig.hub.count(KEYS), sent, "{next:?}");
        if stays {
            page.press("settings.hub.reset_confirm");
            page.worked();
            assert_eq!(page.sharing(), Some(Sharing::Plain), "{next:?}");
        } else {
            assert_eq!(*page.step(), KeyStep::Idle, "{next:?}");
        }
    }
}

/// 창을 닫은 사이 비우지 못했으면 다시 연 창이 그 말과, 이 컴퓨터가 칸을 열 수 있으면 먼저 받으라는 안내를 보인다. 확인란은
/// 다시 켜야 한다.
#[test]
fn an_emptying_that_failed_behind_a_closed_window_is_asked_again() {
    for open in [false, true] {
        let mut page = if open { encrypted() } else { locked() };
        page.press(match open {
            true => "settings.hub.pw_change",
            false => "settings.hub.pw_enter",
        });
        page.press("settings.hub.forgot");
        page.press("settings.hub.lost_both");
        page.press("settings.hub.reset_ack");
        page.rig.hub.refuse(KEYS, 429, "{}");
        page.press("settings.hub.reset_confirm");
        let mut page = page.reopen();
        page.worked();
        assert!(page.asks() && page.shows("settings.hub.reset_failed"));
        assert_eq!(page.shows("settings.hub.reset_readable"), open);
        page.rig.hub.accept(KEYS);
        let sent = page.rig.hub.count(KEYS);
        page.press("settings.hub.reset_confirm");
        assert_eq!(page.rig.hub.count(KEYS), sent);
        assert!(page.asks() && !page.rig.state().keys.is_working());
        page.press("settings.hub.reset_ack");
        page.press("settings.hub.reset_confirm");
        page.worked();
        assert!(!page.asks());
        assert_eq!(page.sharing(), Some(Sharing::Plain));
    }
}

/// 손상된 칸은 이름을 대고 묻는다. 비우다 멈추면 같은 팝업이 까닭을 말하고 이어 갈 수 있다.
#[test]
fn damaged_slots_are_named_before_they_are_emptied() {
    let mut page = signed_in();
    page.rig
        .hub
        .stored(|stored| stored.set(0, Some(b"broken".to_vec())));
    page.press("settings.hub.refresh");
    page.settled();
    for go_on in [false, true] {
        page.press("settings.hub.pw_turn_on");
        page.write_new(NEXT);
        page.press("settings.hub.on_confirm");
        page.worked();
        assert!(page.asks() && page.shows("settings.hub.damaged_ask_title"));
        assert_eq!(page.rig.hub.count(CLEAR_1), 0);
        if !go_on {
            page.press("settings.share.cancel");
            page.settled();
            assert!(!page.asks());
            assert_eq!(*page.step(), KeyStep::Idle);
        }
    }
    page.rig.hub.refuse(CLEAR_1, 503, "{}");
    page.rig.hub.refuse(OVERVIEW, 503, "{}");
    page.press("settings.hub.damaged_ask_confirm");
    page.worked();
    assert!(page.asks() && page.shows("settings.hub.damaged_ask_title"));
    let why = crate::i18n::t_fmt("settings.hub.clear_failed", t("hub.themes.reason_server"));
    assert!(page.says(&why));
    // 창을 닫았다 열어도 이어서 묻는다.
    page.rig.hub.accept(CLEAR_1);
    let mut page = page.reopen();
    assert!(page.asks() && page.shows("settings.hub.damaged_ask_title"));
    page.rig.hub.accept(OVERVIEW);
    page.press("settings.hub.damaged_ask_confirm");
    page.worked();
    assert!(page.shows_a_key());
}

/// 새 복구 키를 들고 있으면 확인될 때까지 버튼으로도 Esc로도 닫히지 않는다. 다른 페이지에 갔다 오거나 창을 닫았다 열어도 다시
/// 묻는다.
#[test]
fn a_change_that_is_not_known_is_asked_about_until_it_is() {
    let (mut page, sent) = Page::unsure(KeyTask::Enable);
    assert!(page.says(t("settings.hub.unsure_key_first")));
    assert!(!page.shows("settings.hub.unsure_close"));
    page.window.key(egui::Key::Escape);
    assert!(!page.window.st.hub.asks.close_key_work);
    page.turn();
    assert!(page.asks_unsure());
    page.press("settings.hub.unsure_again");
    page.checked();
    assert!(page.asks_unsure());
    page.window.show_page(false);
    page.turn();
    page.window.show_page(true);
    page.turn();
    assert!(page.asks_unsure());
    let mut page = page.reopen();
    assert!(page.asks_unsure());

    page.rig.hub.arrives(KEYS, sent);
    page.rig.hub.accept(OVERVIEW);
    let before = page.rig.hub.count(KEYS);
    page.press("settings.hub.unsure_again");
    page.checked();
    assert!(page.shows_a_key());
    assert_eq!(page.rig.hub.count(KEYS), before);
    page.keep();
    assert!(!page.asks());
}

/// 들고 있는 키가 없으면 닫을 수 있고, 페이지가 이어서 말한다.
#[test]
fn a_change_without_a_key_can_be_left() {
    for escape in [false, true] {
        let (mut page, _) = Page::unsure(KeyTask::Disable);
        assert!(!page.says(t("settings.hub.unsure_key")));
        page.rig.hub.accept(OVERVIEW);
        if escape {
            page.key(egui::Key::Escape);
        } else {
            page.press("settings.hub.unsure_close");
        }
        page.checked();
        assert!(!page.asks());
        assert!(page.shows("settings.hub.unsure_title"), "on the page");
    }
}

/// 만료되면 이름을 대고 그 계정으로 다시 로그인하게 한다. 로그인의 단계와 끝은 팝업에 보이고, 취소는 로그인만 그만둔다.
#[test]
fn an_expired_check_signs_in_from_its_popup() {
    let (mut page, sent) = Page::unsure(KeyTask::Recover);
    page.rig.hub.end_login();
    page.press("settings.hub.unsure_again");
    page.checked();
    assert!(page.asks_unsure());
    assert!(page.says(&crate::i18n::t_args(
        "settings.hub.unsure_expired",
        &[NAME, "GitHub"]
    )));
    assert!(page.shows("settings.hub.expired_unsure"), "behind it");

    page.rig.hub.accept(OVERVIEW);
    page.rig.hub.accept(TOKEN);
    let start = |page: &mut Page| {
        page.window.press("settings.hub.sign_in_again");
        let asks = page.window.st.hub.take_asks();
        let (number, address) = page.rig.ask(asks).expect("an address");
        page.show();
        assert!(page.shows("settings.hub.opening"));
        page.rig.service.browser_answered(number, true);
        page.show();
        address
    };
    start(&mut page);
    page.key(egui::Key::Escape);
    assert!(page.asks_unsure() && page.shows("settings.hub.waiting"));
    page.press("settings.share.cancel");
    page.until("the end", |state| {
        matches!(state.sign_in, SignInState::Ended(_))
    });
    assert!(page.asks_unsure() && page.shows("settings.hub.canceled"));

    let address = start(&mut page);
    page.rig
        .hub
        .stored(|stored| stored.account = Some(OTHER_ACCOUNT));
    let browser = page.rig.hub.approve(address.expose());
    page.until("the end", |state| {
        matches!(state.sign_in, SignInState::Ended(_))
    });
    browser.join().expect("the browser");
    assert!(page.asks_unsure() && page.shows("settings.hub.unsure_other"));

    page.rig.hub.stored(|stored| stored.account = None);
    page.rig.hub.arrives(KEYS, sent);
    let address = start(&mut page);
    let browser = page.rig.hub.approve(address.expose());
    page.until("the check", |state| state.keys.new_key.is_some());
    browser.join().expect("the browser");
    page.settled();
    assert!(page.shows_a_key());
    assert_eq!(page.toasts, []);
}

/// 하던 작업의 팝업은 답을 모르게 되면 그 자리에서 확인하는 팝업이 된다.
#[test]
fn a_popup_turns_into_the_check_when_its_answer_is_lost() {
    let mut page = encrypted();
    page.press("settings.hub.pw_turn_off");
    page.write("settings.hub.pw_current", FIRST);
    page.rig.hub.cut(KEYS, false);
    page.rig.hub.cut(KEYS, false);
    page.rig.hub.refuse(OVERVIEW, 503, "{}");
    page.press("settings.hub.off_confirm");
    page.worked();
    assert!(page.asks_unsure());
    page.rig.hub.accept(OVERVIEW);
    page.press("settings.hub.unsure_again");
    page.checked();
    assert!(!page.asks() && page.shows("settings.hub.unsure_title"));
}

/// 적은 복구 키는 창이 맡기는 부탁의 `Debug`에 나오지 않는다.
#[test]
fn a_typed_recovery_key_stays_out_of_debug() {
    let (mut page, key) = Page::with_recovery_key();
    page.press("settings.hub.pw_change");
    page.press("settings.hub.forgot");
    page.write("settings.hub.recover_field", &key);
    page.press("settings.hub.next");
    page.write_new(NEXT);
    page.window.press("settings.hub.change_confirm");
    let asks = page.window.st.hub.take_asks();
    let shown = format!("{asks:?}");
    assert!(shown.contains("Recover"), "{shown}");
    assert!(RecoveryKey::parse(&key).is_ok());
    assert!(!shown.contains(&key) && !shown.contains(&key.replace('-', "")));
    assert!(!shown.contains(NEXT));
}
