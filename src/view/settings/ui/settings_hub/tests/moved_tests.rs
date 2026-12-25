//! 복구, 모두 비우기, 손상된 칸의 팝업이 떠 있는 동안 계정이나 로그인이 달라진 때.

use tasty_hub_account::{ReadError, Sharing};

use super::passphrase_tests::WAIT;
use super::*;
use crate::app::hub_account::tests::key_tests::{FIRST, KEYS};
use crate::app::hub_account::{KeyInput, KeyStep};

const NEXT: &str = "PASS-window-88";
const THEIRS: &str = "PASS-window-99";
const CLEAR_2: &str = "DELETE /api/v1/me/settings/slots/2";
const CLEAR_3: &str = "DELETE /api/v1/me/settings/slots/3";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Popup {
    /// 복구 키를 적는 화면.
    Key,
    /// 복구 키로 연 뒤 새 암호를 적는 화면.
    NewPassphrase,
    StartOver,
    /// 손상된 두 칸을 묻는다.
    Damaged,
    /// 그 가운데 앞 칸을 비우고 멈췄다.
    HalfCleaned,
}

/// 팝업이 떠 있는 동안 일어난 일.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    Same,
    SlotSaved,
    KeysChanged,
    /// 이 컴퓨터가 앞서 보낸 변경이 적용됐다.
    OwnChange,
    OlderSlot,
    /// 목록 전체를 거절한다.
    Refused,
    Unread,
    KeyStore,
    Expired,
}

const THENS: [Then; 9] = [
    Then::Same,
    Then::SlotSaved,
    Then::KeysChanged,
    Then::OwnChange,
    Then::OlderSlot,
    Then::Refused,
    Then::Unread,
    Then::KeyStore,
    Then::Expired,
];

/// 페이지에 남은 충돌의 말.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Told {
    Nothing,
    /// 제목만 있다.
    Title,
    /// 하려던 것은 되지 않았다.
    NotDone,
    /// 손상된 칸은 비웠다.
    Cleared,
}

fn refused_store() -> KeyError {
    KeyError::Denied("the key store refused".to_owned())
}

impl Page {
    /// 켠 암호의 복구 키를 아는 페이지. `open`이 거짓이면 이 컴퓨터에 데이터 키가 없다.
    fn knows_the_key(open: bool) -> (Self, String) {
        let (mut rig, _, key) = Rig::with_recovery_key();
        let work = document("newer", "");
        rig.hub.stored(|stored| stored.other_saves(0, &work));
        if !open {
            rig.sign_out();
            rig.sign_in();
        }
        let mut page = Self::open(rig);
        page.settled();
        page.toasts.clear();
        let sharing = if open {
            Sharing::Encrypted
        } else {
            Sharing::Locked
        };
        assert_eq!(page.sharing(), Some(sharing));
        (page, key.to_text().to_string())
    }

    fn forgets(&mut self) {
        let locked = self.sharing() == Some(Sharing::Locked);
        self.press(if locked {
            "settings.hub.pw_enter"
        } else {
            "settings.hub.pw_change"
        });
        self.press("settings.hub.forgot");
    }

    fn opens(&mut self, popup: Popup, key: &str) {
        match popup {
            Popup::Key => {
                self.forgets();
                self.write("settings.hub.recover_field", key);
            }
            Popup::NewPassphrase => {
                self.opens(Popup::Key, key);
                self.press("settings.hub.next");
                self.write_new(NEXT);
            }
            Popup::StartOver => {
                self.forgets();
                self.press("settings.hub.lost_both");
                self.press("settings.hub.reset_ack");
            }
            Popup::Damaged => {
                self.press("settings.hub.pw_change");
                self.write("settings.hub.pw_current", FIRST);
                self.write_new(NEXT);
                self.press("settings.hub.change_confirm");
                self.worked();
            }
            Popup::HalfCleaned => {
                self.opens(Popup::Damaged, key);
                // 비우지 않은 것이 확실한 실패다.
                self.rig.hub.refuse(CLEAR_3, 429, "{}");
                self.rig.hub.refuse(OVERVIEW, 503, "{}");
                self.press("settings.hub.damaged_ask_confirm");
                self.worked();
                self.rig.hub.accept(CLEAR_3);
                self.rig.hub.accept(OVERVIEW);
            }
        }
        assert!(self.shows(title(popup)), "{popup:?}");
    }

    /// 팝업 아래의 페이지가 새로 읽고, 닫으며 부탁한 것까지 앱에 넘긴다.
    fn reads_below(&mut self) {
        self.window.st.hub.asks.refresh = true;
        self.turn();
        self.settled();
        self.turn();
        self.window.draw();
    }

    fn confirms_the_cleaning(&mut self) {
        self.press("settings.hub.damaged_ask_confirm");
        self.worked();
        self.turn();
        self.window.draw();
    }

    fn key_store_blocks(&mut self) {
        let (_held, release) = self.rig.hub.hold(OVERVIEW);
        self.window.st.hub.asks.refresh = true;
        self.turn();
        self.rig.fail_the_read(ReadError::KeyStore(refused_store()));
        drop(release);
        self.show();
        self.turn();
        self.window.draw();
    }

    fn told(&mut self) -> Told {
        let Some(conflict) = self.rig.state().conflict else {
            return Told::Nothing;
        };
        if self.sharing().is_some() {
            assert!(self.shows("settings.hub.op_conflict"), "{conflict:?}");
        }
        assert!(!conflict.unsure, "{conflict:?}");
        match (conflict.untouched, conflict.cleared) {
            (true, false) => {
                assert!(!self.shows("settings.hub.op_conflict_desc"));
                Told::Title
            }
            (false, true) => Told::Cleared,
            (false, false) => Told::NotDone,
            (true, true) => panic!("{conflict:?}"),
        }
    }
}

fn title(popup: Popup) -> &'static str {
    match popup {
        Popup::Key => "settings.hub.recover_title",
        Popup::NewPassphrase => "settings.hub.recover_new_title",
        Popup::StartOver => "settings.hub.reset_title",
        Popup::Damaged | Popup::HalfCleaned => "settings.hub.damaged_ask_title",
    }
}

/// 팝업을 열고 `then`이 일어난 뒤 페이지가 새로 읽었다.
fn met(popup: Popup, then: Then, open: bool) -> (Page, String) {
    let (mut page, key) = Page::knows_the_key(open);
    let cleans = matches!(popup, Popup::Damaged | Popup::HalfCleaned);
    let older = page.rig.hub.stored(|stored| {
        let older = stored.slots[0].clone();
        stored.other_saves(0, &document("newest", ""));
        if cleans {
            stored.set(1, Some(b"broken".to_vec()));
            stored.set(2, Some(b"broken".to_vec()));
        }
        older
    });
    page.reads_below();
    let sent = page.rig.hub.count(KEYS);
    if then == Then::OwnChange {
        let listed = page::listed(page.rig.state()).expect("a list").clone();
        // 손상된 칸을 비우지 않고 보내는 변경은 모두 비우기뿐이다.
        let input = if cleans {
            KeyInput::StartOver
        } else {
            KeyInput::Renew(tasty_hub_account::Password::new(FIRST))
        };
        page.rig.lose(&listed, input);
        page.show();
        // 확인하지 못했다는 알림이 암호 영역을 창 아래로 민다. 본 알림은 새로 읽으면 사라진다.
        page.window.draw();
        page.reads_below();
    }
    page.opens(popup, &key);
    match then {
        Then::Same => page.reads_below(),
        Then::SlotSaved => {
            let theirs = document("theirs", "");
            page.rig.hub.stored(|stored| stored.other_saves(0, &theirs));
            page.reads_below();
        }
        Then::KeysChanged => {
            page.rig.hub.stored(|stored| {
                // 다른 기기도 손상된 칸을 비워야 암호를 바꿀 수 있다.
                if cleans {
                    stored.set(1, None);
                    stored.set(2, None);
                }
                stored.other_sets_password(THEIRS);
            });
            page.reads_below();
        }
        Then::OwnChange => {
            assert_eq!(page.rig.hub.arrives(KEYS, sent), 200);
            page.reads_below();
        }
        Then::OlderSlot => {
            page.rig.hub.stored(|stored| stored.slots[0] = older);
            page.reads_below();
        }
        Then::Refused => {
            let newer = serde_json::json!({ "v": 9, "mode": "plain", "key_epoch": 9 });
            page.rig.hub.stored(|stored| stored.key_state = Some(newer));
            page.reads_below();
        }
        Then::Unread => {
            page.rig.hub.refuse(OVERVIEW, 503, "{}");
            page.reads_below();
        }
        Then::KeyStore => page.key_store_blocks(),
        Then::Expired => {
            page.rig.expire();
            page.show();
            page.turn();
            page.window.draw();
        }
    }
    (page, key)
}

/// 복구는 키 상태만 같으면 이 컴퓨터에 키가 없어도 적은 것까지 남고, 새 목록을 바탕으로 한 번 보낸다. 그 밖에는 닫고, 다른
/// 곳에서 암호가 바뀐 것만 제목으로 알린다.
#[test]
fn a_recovery_goes_on_while_the_keys_are_the_same() {
    for popup in [Popup::Key, Popup::NewPassphrase] {
        for open in [true, false] {
            for then in THENS {
                // 이 컴퓨터에 키가 없으면 앞서 보낸 새 복구 키도 없다.
                if then == Then::OwnChange && !open {
                    continue;
                }
                let what = format!("{popup:?} {open} {then:?}");
                let (mut page, _) = met(popup, then, open);
                let stays = matches!(then, Then::Same | Then::SlotSaved);
                // 이 컴퓨터의 변경이 확인되면 그 복구 키의 팝업이 이어진다.
                let own = then == Then::OwnChange;
                assert_eq!(page.asks(), stays || own, "{what}");
                assert_eq!(page.shows(title(popup)), stays, "{what}");
                assert_eq!(page.shows_a_key(), own, "{what}");
                let told = if then == Then::KeysChanged {
                    Told::Title
                } else {
                    Told::Nothing
                };
                assert_eq!(page.told(), told, "{what}");
                assert_eq!(
                    page.shows("settings.hub.store_title"),
                    then == Then::KeyStore,
                    "{what}"
                );
                assert_eq!(page.toasts, [], "{what}");
                if !stays {
                    continue;
                }
                let sent = page.rig.hub.count(KEYS);
                if popup == Popup::Key {
                    page.press("settings.hub.next");
                    page.write_new(NEXT);
                }
                page.press("settings.hub.change_confirm");
                page.worked();
                assert!(page.shows_a_key(), "{what}");
                assert_eq!(page.rig.hub.count(KEYS), sent + 1, "{what}");
                page.rig.hub.stored(|stored| stored.unlock(NEXT));
            }
        }
    }
}

/// 칸이 바뀐 새 목록 위에 남은 복구에서 모두 비우기로 넘어가면 그 목록의 칸을 묻는다.
#[test]
fn emptying_everything_from_a_recovery_asks_about_the_new_list() {
    let (mut page, _) = met(Popup::Key, Then::SlotSaved, true);
    page.press("settings.hub.lost_both");
    page.turn();
    page.window.draw();
    assert!(page.asks() && page.shows("settings.hub.reset_title"));
    assert_eq!(page.told(), Told::Nothing);
    page.press("settings.hub.reset_ack");
    page.press("settings.hub.reset_confirm");
    page.worked();
    assert_eq!(page.sharing(), Some(Sharing::Plain));
}

/// 틀린 복구 키라는 말도 칸만 바뀐 새 목록에서는 남는다.
#[test]
fn a_wrong_recovery_key_is_still_told_after_a_slot_was_saved() {
    let (_, _, other) = Rig::with_recovery_key();
    let (mut page, _) = Page::knows_the_key(true);
    page.opens(Popup::Key, &other.to_text());
    page.press("settings.hub.next");
    assert!(page.shows("settings.hub.recover_wrong"));
    let theirs = document("theirs", "");
    page.rig.hub.stored(|stored| stored.other_saves(0, &theirs));
    page.reads_below();
    assert!(page.asks() && page.shows("settings.hub.recover_wrong"));
}

/// 모두 비우기의 동의는 물은 때의 세 칸에만 묶인다. 칸 하나만 달라져도 비우지 않고 닫는다.
#[test]
fn emptying_everything_ends_when_anything_changed() {
    for then in THENS {
        let (mut page, _) = met(Popup::StartOver, then, true);
        let stays = then == Then::Same;
        let own = then == Then::OwnChange;
        assert_eq!(page.asks(), stays || own, "{then:?}");
        assert_eq!(page.shows_a_key(), own, "{then:?}");
        let told = match then {
            Then::SlotSaved | Then::KeysChanged => Told::Title,
            _ => Told::Nothing,
        };
        assert_eq!(page.told(), told, "{then:?}");
        assert_eq!(
            page.shows("settings.hub.store_title"),
            then == Then::KeyStore,
            "{then:?}"
        );
        assert_eq!(page.toasts, [], "{then:?}");
        let kept = |page: &Page| {
            let filled = |stored: &mut crate::app::hub_account::tests::stored::Stored| {
                stored.slots[0].payload.is_some()
            };
            page.rig.hub.stored(filled)
        };
        assert!(kept(&page), "{then:?}");
        if stays {
            let sent = page.rig.hub.count(KEYS);
            page.press("settings.hub.reset_confirm");
            page.worked();
            assert_eq!(page.rig.hub.count(KEYS), sent + 1);
            assert!(!kept(&page));
        }
    }
}

/// 손상된 칸을 묻는 두 팝업. 참이면 앞 칸을 이미 비웠다.
const CLEANINGS: [(Popup, bool); 2] = [(Popup::Damaged, false), (Popup::HalfCleaned, true)];

/// 손상된 칸의 동의는 물은 세대에 묶이므로 새 목록이 와도 남는다. 누르면 할 수 있을 때만 물은 칸을 비우고 이어 간다.
#[test]
fn a_question_about_damaged_slots_stays_over_a_new_list() {
    for (popup, cleared) in CLEANINGS {
        for (then, wanted) in [
            (Then::Same, Told::Nothing),
            (Then::SlotSaved, Told::Nothing),
            (Then::KeysChanged, Told::NotDone),
            // 이 컴퓨터의 모두 비우기가 물은 칸도 비웠다.
            (Then::OwnChange, Told::Cleared),
            // 행이나 막힌 화면이 말한다. 아무것도 비우거나 보내지 않았다.
            (Then::OlderSlot, Told::Nothing),
            (Then::Refused, Told::Nothing),
        ] {
            // 칸을 이미 비웠으면 앞서 보낸 변경은 더는 적용될 수 없다.
            if cleared && then == Then::OwnChange {
                continue;
            }
            let what = format!("{popup:?} {then:?}");
            let (mut page, _) = met(popup, then, true);
            assert!(page.asks() && page.shows(title(popup)), "{what}");
            assert_eq!(page.told(), Told::Nothing, "{what}");
            let sent = page.rig.hub.count(KEYS);
            page.confirms_the_cleaning();
            let done = matches!(then, Then::Same | Then::SlotSaved);
            assert_eq!(page.shows_a_key(), done, "{what}");
            assert_eq!(page.rig.hub.count(KEYS), sent + usize::from(done), "{what}");
            let told = if cleared && !done {
                Told::Cleared
            } else {
                wanted
            };
            assert_eq!(page.told(), told, "{what}");
            if done {
                let filled = page.rig.hub.stored(|stored| {
                    let slots = stored.slots.each_ref();
                    slots.map(|slot| slot.payload.is_some())
                });
                assert_eq!(filled, [true, false, false], "{what}");
            }
        }
    }
}

/// 키 저장소가 막히면 비워도 이어 갈 수 없으므로 닫고, 이미 비운 칸은 목록이 온 뒤에 말한다. 만료돼도 닫힌다.
#[test]
fn a_question_about_damaged_slots_ends_with_the_key_store_or_the_login() {
    for (popup, cleared) in CLEANINGS {
        for then in [Then::KeyStore, Then::Expired] {
            let what = format!("{popup:?} {then:?}");
            let (mut page, _) = met(popup, then, true);
            assert!(!page.asks(), "{what}");
            assert_eq!(page.rig.state().keys.step, KeyStep::Idle, "{what}");
            assert_eq!(page.told(), Told::Nothing, "{what}");
            let blocked = then == Then::KeyStore;
            assert_eq!(page.shows("settings.hub.store_title"), blocked, "{what}");
            if blocked {
                page.reads_below();
                let told = if cleared {
                    Told::Cleared
                } else {
                    Told::Nothing
                };
                assert_eq!(page.told(), told, "{what}");
            }
        }
    }
}

/// 물은 칸을 모두 비웠는데 읽지만 못했으면 하려던 작업의 팝업이 그렇게 말한다. 다시 누르면 먼저 읽고 이어 간다.
#[test]
fn a_cleaning_that_could_not_be_read_is_told_by_the_work() {
    for (popup, _) in CLEANINGS {
        let (mut page, _) = met(popup, Then::Unread, true);
        assert!(page.asks() && page.shows(title(popup)), "{popup:?}");
        let sent = page.rig.hub.count(KEYS);
        page.confirms_the_cleaning();
        assert!(page.shows("settings.hub.change_failed"), "{popup:?}");
        let why = crate::i18n::t_fmt(
            "settings.hub.op_failed_cleared",
            t("hub.themes.reason_server"),
        );
        assert!(page.says(&why), "{popup:?}");
        assert_eq!(page.rig.hub.count(KEYS), sent, "{popup:?}");
        page.rig.hub.accept(OVERVIEW);
        page.press("settings.hub.change_confirm");
        page.worked();
        assert!(page.shows_a_key(), "{popup:?}");
        assert_eq!(page.rig.hub.count(KEYS), sent + 1, "{popup:?}");
        assert_eq!(page.rig.hub.count(CLEAR_2), 1, "{popup:?}");
    }
}

/// 비운 뒤 읽지 못한 것을 말하던 팝업을 어떻게 떠나도, 비운 칸을 손상된 채로 보이지 않는다. 읽지 못하면 그 까닭을 보인다.
#[test]
fn leaving_a_cleaning_that_could_not_be_read_shows_no_old_slots() {
    for way in ["cancel", "escape", "forgot", "another page", "reopen"] {
        for read in [false, true] {
            let what = format!("{way} {read}");
            let (mut page, _) = met(Popup::Damaged, Then::Same, true);
            assert!(page.shows("settings.hub.damaged_desc"), "{what}");
            page.rig.hub.refuse(OVERVIEW, 503, "{}");
            page.confirms_the_cleaning();
            assert!(page.shows("settings.hub.change_failed"), "{what}");
            let sent = page.rig.hub.count(KEYS);
            if read {
                page.rig.hub.accept(OVERVIEW);
            }
            match way {
                "escape" => page.key(egui::Key::Escape),
                "reopen" => page = page.reopen(),
                "another page" => {
                    page.window.show_page(false);
                    page.turn();
                    page.window.show_page(true);
                    page.turn();
                    page.press("settings.share.cancel");
                }
                "forgot" => page.press("settings.hub.forgot"),
                _ => page.press("settings.share.cancel"),
            }
            page.turn();
            page.settled();
            page.turn();
            page.window.draw();
            assert!(!page.shows("settings.hub.damaged_desc"), "{what}");
            assert!(!page.shows("settings.hub.change_failed"), "{what}");
            assert_eq!(page.shows("settings.hub.load_failed"), !read, "{what}");
            assert_eq!(page.asks(), way == "forgot" && read, "{what}");
            assert_eq!(page.rig.hub.count(KEYS), sent, "{what}");
            let cleared = (page.rig.hub.count(CLEAR_2), page.rig.hub.count(CLEAR_3));
            assert_eq!(cleared, (1, 1), "{what}");
        }
    }
}

/// 창을 다시 연 뒤에 이어 보이는 새 암호의 팝업은 복구 키를 모른다. 버튼을 누르면 복구 키부터 묻고, 적은 새 암호를 남기며,
/// 다시 누르기 전에는 보내지 않는다.
#[test]
fn a_reopened_recovery_asks_for_the_key_and_sends_nothing_by_itself() {
    let (mut page, key) = Page::knows_the_key(true);
    page.opens(Popup::NewPassphrase, &key);
    page.rig.hub.refuse(KEYS, 429, "{}");
    page.press("settings.hub.change_confirm");
    let mut page = page.reopen();
    page.worked();
    assert!(page.asks() && page.shows("settings.hub.change_failed"));
    page.rig.hub.accept(KEYS);
    let sent = page.rig.hub.count(KEYS);
    page.write_new(NEXT);
    page.press("settings.hub.change_confirm");
    assert!(page.shows("settings.hub.recover_title"));
    assert_eq!(page.rig.hub.count(KEYS), sent);
    page.write("settings.hub.recover_field", &key);
    page.press("settings.hub.next");
    assert!(page.shows("settings.hub.recover_new_title"));
    assert_eq!(page.rig.hub.count(KEYS), sent);
    assert!(!page.rig.state().keys.is_working());
    page.press("settings.hub.change_confirm");
    page.worked();
    assert!(page.shows_a_key());
    assert_eq!(page.rig.hub.count(KEYS), sent + 1);
    page.rig.hub.stored(|stored| stored.unlock(NEXT));
}

/// 키 정보를 읽을 수 없는 페이지에서 물은 모두 비우기도, 읽을 수 있게 바뀌면 닫고 바뀌었다고 한다.
#[test]
fn emptying_an_unreadable_account_ends_when_it_can_be_read() {
    let (mut page, _) = Page::knows_the_key(true);
    let bad = serde_json::json!({ "v": 1, "mode": "other", "key_epoch": 2 });
    let good = page.rig.hub.stored(|stored| stored.key_state.replace(bad));
    page.reads_below();
    page.press("settings.hub.start_over");
    page.press("settings.hub.reset_ack");
    assert!(page.shows("settings.hub.reset_title"));
    let sent = page.rig.hub.count(KEYS);
    page.rig.hub.stored(|stored| stored.key_state = good);
    page.reads_below();
    assert!(!page.asks());
    assert_eq!(page.told(), Told::Title);
    assert_eq!(page.rig.hub.count(KEYS), sent);
}

/// 손상된 칸을 비운 뒤 변경의 응답을 잃고 거절할 상태를 읽으면, 막힌 화면 위에서 바뀌었다고 하지 않고 확인하지 못했다고 한다.
/// 들고 있는 새 복구 키도 말한다. 응답을 잃지 않고 거절됐으면 바뀌었다고 한다.
#[test]
fn a_lost_change_after_a_cleaning_is_unsure_over_a_refused_page() {
    for lost in [true, false] {
        let (mut page, key) = Page::knows_the_key(true);
        page.rig
            .hub
            .stored(|stored| stored.set(1, Some(b"broken".to_vec())));
        page.reads_below();
        page.opens(Popup::Damaged, &key);
        if lost {
            page.rig.hub.cut(KEYS, true);
            page.rig.hub.cut(KEYS, true);
        } else {
            page.rig.hub.refuse(KEYS, 409, "{}");
        }
        let (held, release) = page.rig.hub.hold(KEYS);
        page.press("settings.hub.damaged_ask_confirm");
        held.recv_timeout(WAIT).expect("the change");
        let newer = serde_json::json!({ "v": 9, "mode": "plain", "key_epoch": 9 });
        page.rig.hub.stored(|stored| stored.key_state = Some(newer));
        drop(release);
        page.worked();
        page.window.draw();
        assert!(!page.asks(), "{lost}");
        assert_eq!(page.sharing(), None, "{lost}");
        assert_eq!(page.shows("settings.hub.unsure_title"), lost);
        assert_eq!(page.shows("settings.hub.op_conflict"), !lost);
        let body = if lost {
            "settings.hub.op_conflict_unsure_cleared_unread"
        } else {
            "settings.hub.op_conflict_cleared_unread"
        };
        assert!(page.says(t(body)), "{lost}");
        assert_eq!(page.says(t("settings.hub.unsure_key")), lost);
    }
}
