//! 공유 암호의 팝업과 새 복구 키의 팝업. 칸에 적는 것까지 실제 창의 입력으로 한다.

use tasty_hub_account::Sharing;
use tasty_utils::local_path::LocalPathExt as _;

use super::super::super::super::super::file_chooser::FileChooserMode;
use super::super::super::FILE_PICKER_POPUP_ID;
use super::*;
use crate::app::hub_account::tests::fake::TOKEN;
use crate::app::hub_account::tests::key_tests::{FIRST, KEYS, new};
use crate::app::hub_account::{KeyInput, KeyStep};

pub(super) const LONG: &str = "PASS-window-55";
pub(super) const WAIT: std::time::Duration = std::time::Duration::from_secs(20);

impl Page {
    /// `label`의 아래에 있는 칸에 적는다.
    pub(super) fn write(&mut self, label: &str, text: &str) {
        let at = self.window.at(label) + egui::vec2(0.0, 24.0);
        self.window.click(at);
        self.type_in(text);
    }

    /// 칸을 누르지 않고 지금 포커스에 적는다.
    fn type_in(&mut self, text: &str) {
        let st = &mut self.window.st;
        self.window.h.key(st, egui::Key::A, Some(text));
        self.window.draw();
    }

    pub(super) fn write_new(&mut self, password: &str) {
        self.write("settings.hub.pw_new", password);
        self.write("settings.hub.pw_repeat", password);
    }

    pub(super) fn worked(&mut self) {
        self.until("the passphrase work", |state| !state.keys.is_working());
        self.settled();
    }

    pub(super) fn sharing(&self) -> Option<Sharing> {
        let listed = page::listed(self.rig.state());
        listed.and_then(|listed| listed.snapshot.sharing())
    }

    pub(super) fn shows_a_key(&mut self) -> bool {
        self.asks() && self.shows("settings.hub.key_title")
    }

    pub(super) fn keep(&mut self) {
        self.press("settings.hub.key_ack");
        self.press("settings.hub.done");
        assert!(!self.asks());
    }

    pub(super) fn key(&mut self, key: egui::Key) {
        self.window.key(key);
        self.turn();
    }

    /// 창을 닫았다 연다.
    pub(super) fn reopen(mut self) -> Self {
        self.rig.service.window_closed();
        let mut page = Self::open(self.rig);
        page.settled();
        page
    }
}

pub(super) fn encrypted() -> Page {
    let mut page = Page::open(Rig::encrypted().0);
    page.settled();
    page.toasts.clear();
    page
}

/// 다른 기기가 암호를 켜 두어 이 컴퓨터가 칸을 열지 못한다.
pub(super) fn locked() -> Page {
    let page = signed_in();
    page.rig
        .hub
        .stored(|stored| stored.other_sets_password(LONG));
    let mut page = page.reopen();
    assert_eq!(page.sharing(), Some(Sharing::Locked));
    page.toasts.clear();
    page
}

/// 켜면 같은 자리에서 새 복구 키를 보이고, 간직했다고 해야만 닫힌다.
#[test]
fn turning_it_on_ends_with_the_key() {
    let mut page = signed_in();
    page.press("settings.hub.pw_turn_on");
    assert!(page.asks() && page.shows("settings.hub.on_desc"));
    page.press("settings.hub.on_confirm");
    page.write_new("short");
    page.press("settings.hub.on_confirm");
    assert!(page.shows("settings.hub.pw_short"));
    assert_eq!(page.rig.hub.count(KEYS), 0);
    page.press("settings.share.cancel");
    assert!(!page.asks());

    // 다시 열면 앞서 적은 것이 없다.
    page.press("settings.hub.pw_turn_on");
    assert!(!page.shows("settings.hub.pw_short"));
    page.write_new(LONG);
    page.press("settings.hub.on_confirm");
    page.worked();
    assert!(page.shows_a_key());
    assert_eq!(
        (page.sharing(), page.rig.hub.count(KEYS)),
        (Some(Sharing::Encrypted), 1)
    );
    page.press("settings.hub.done");
    assert!(page.shows_a_key());
    // Esc는 닫았다 다시 열지도 않는다. 켜 둔 확인란이 그대로다.
    page.press("settings.hub.key_ack");
    page.key(egui::Key::Escape);
    page.window.draw();
    assert!(page.shows_a_key());
    page.press("settings.hub.done");
    assert!(!page.asks());
    assert!(page.shows("settings.hub.pw_change") && !page.shows("settings.hub.pw_turn_on"));
    assert_eq!((page.rig.key(), page.toasts.len()), (None, 0));
}

/// 팝업을 열면 처음으로 빈 칸에 바로 적을 수 있다.
#[test]
fn the_first_field_can_be_typed_in_at_once() {
    let mut page = signed_in();
    page.press("settings.hub.pw_turn_on");
    page.type_in(LONG);
    // 칸 옆의 보기 버튼을 지난다.
    page.key(egui::Key::Tab);
    page.key(egui::Key::Tab);
    page.type_in(LONG);
    page.key(egui::Key::Enter);
    page.worked();
    assert!(page.shows_a_key());
    assert_eq!(page.sharing(), Some(Sharing::Encrypted));

    let mut page = encrypted();
    page.press("settings.hub.pw_turn_off");
    page.type_in(FIRST);
    page.key(egui::Key::Enter);
    page.worked();
    assert_eq!(page.sharing(), Some(Sharing::Plain));
}

/// 바꾸기와 새 복구 키는 옛 키가 쓸 수 없게 됐다고 하고, 끄기는 키 없이 끝난다.
#[test]
fn each_work_goes_through_its_own_popup() {
    for (open, confirm, key, sharing) in [
        ("pw_change", "change_confirm", true, Sharing::Encrypted),
        ("pw_new_key", "new_key_confirm", true, Sharing::Encrypted),
        ("pw_turn_off", "off_confirm", false, Sharing::Plain),
    ] {
        let mut page = encrypted();
        page.press(&format!("settings.hub.{open}"));
        page.write("settings.hub.pw_current", FIRST);
        if open == "pw_change" {
            page.write_new(LONG);
        }
        page.press(&format!("settings.hub.{confirm}"));
        page.worked();
        assert_eq!(page.shows_a_key(), key, "{open}");
        assert_eq!(page.says(t("settings.hub.key_old")), key, "{open}");
        assert_eq!(page.sharing(), Some(sharing), "{open}");
        if key {
            page.keep();
        }
        assert!(!page.asks() && page.toasts.is_empty(), "{open}");
    }
}

/// 틀린 암호는 팝업에 머문다. 적은 것은 남고, 닫은 뒤 다시 열면 말도 글도 없다.
#[test]
fn a_wrong_passphrase_stays_in_its_popup() {
    let mut page = encrypted();
    page.press("settings.hub.pw_turn_off");
    page.write("settings.hub.pw_current", LONG);
    page.press("settings.hub.off_confirm");
    page.worked();
    assert!(page.asks() && page.shows("settings.hub.pw_wrong"));
    page.press("settings.share.cancel");
    assert!(!page.asks());
    assert_eq!(page.rig.state().keys.step, KeyStep::Idle);
    page.press("settings.hub.pw_turn_off");
    assert!(!page.shows("settings.hub.pw_wrong"));
    page.press("settings.hub.off_confirm");
    assert!(!page.rig.state().keys.is_working(), "nothing is typed");

    page.write("settings.hub.pw_current", FIRST);
    page.press("settings.hub.off_confirm");
    page.worked();
    assert!(!page.asks());
    assert_eq!(page.sharing(), Some(Sharing::Plain));
}

/// 새 목록에서도 암호를 켤 수 있으면 적던 것을 그대로 두고 그 목록으로 보낸다. 이미 켜졌으면 묻던 것을 거두고 보내지 않는다.
#[test]
fn a_popup_is_withdrawn_when_its_work_can_not_be_done() {
    for changed in [false, true] {
        let mut page = signed_in();
        page.press("settings.hub.pw_turn_on");
        page.write_new(LONG);
        if changed {
            page.rig
                .hub
                .stored(|stored| stored.other_sets_password(FIRST));
        } else {
            let newer = document("newer", "");
            page.rig.hub.stored(|stored| stored.other_saves(0, &newer));
        }
        page.window.st.hub.asks.refresh = true;
        page.turn();
        page.settled();
        assert_eq!(page.asks(), !changed);
        assert_eq!(page.rig.hub.count(KEYS), 0);
        if !changed {
            page.press("settings.hub.on_confirm");
            page.worked();
            assert!(page.shows_a_key());
        }
    }
}

/// 잠긴 계정에서 누른 저장은 암호를 넣은 뒤 그 칸의 저장 화면으로 이어진다. 행에서 연 암호 입력은 페이지로 돌아온다.
#[test]
fn a_save_goes_on_after_the_passphrase() {
    let title = |n: &str| crate::i18n::t_fmt("settings.hub.save_screen", n);
    let mut page = locked();
    page.press("settings.hub.save_here");
    assert!(page.asks() && page.shows("settings.hub.enter_desc"));
    page.write("settings.hub.password", FIRST);
    page.press("settings.hub.enter_confirm");
    page.worked();
    assert!(page.asks() && page.shows("settings.hub.pw_wrong"));
    page.press("settings.share.cancel");
    page.window.draw();
    assert!(!page.says(&title("3")), "it was given up");

    page.press("settings.hub.save_here");
    page.write("settings.hub.password", LONG);
    page.press("settings.hub.enter_confirm");
    page.worked();
    assert!(!page.asks() && page.says(&title("3")));
    assert_eq!(page.rig.hub.count(KEYS), 0);

    let mut page = locked();
    let row = page.window.first_at("settings.hub.pw_enter");
    page.window.click(row);
    page.turn();
    page.write("settings.hub.password", LONG);
    page.press("settings.hub.enter_confirm");
    page.worked();
    assert!(!page.asks() && page.says("work") && !page.says(&title("1")));
}

/// 처리하는 동안 팝업은 닫히지 않고, 창을 닫았다 열어도 그 팝업부터 보인다.
#[test]
fn the_popup_stays_while_it_works() {
    let mut page = encrypted();
    let (held, release) = page.rig.hub.hold(KEYS);
    page.press("settings.hub.pw_new_key");
    page.write("settings.hub.pw_current", FIRST);
    page.press("settings.hub.new_key_confirm");
    held.recv_timeout(WAIT).expect("the request");
    page.press("settings.share.cancel");
    page.key(egui::Key::Escape);
    page.window.wait();
    assert!(page.asks() && page.shows("settings.hub.new_key_working"));
    page.rig.service.window_closed();
    // 답을 붙잡아 두어 새로 읽는 목록은 아직 오지 않는다.
    let mut page = Page::open(page.rig);
    page.window.wait();
    assert!(page.asks() && page.shows("settings.hub.new_key_working"));
    drop(release);
    page.worked();
    assert!(page.shows_a_key());
}

/// 답을 잃으면 팝업을 닫고 페이지가 말한다. 되지 않은 변경의 키는 보이지 않는다.
#[test]
fn a_lost_answer_is_told_on_the_page() {
    let mut page = encrypted();
    page.rig.hub.cut(KEYS, false);
    page.rig.hub.cut(KEYS, false);
    page.press("settings.hub.pw_new_key");
    page.write("settings.hub.pw_current", FIRST);
    page.press("settings.hub.new_key_confirm");
    page.worked();
    assert!(!page.asks());
    assert!(page.shows("settings.hub.unsure_title"));
    assert!(page.says(t("settings.hub.unsure_key")));
}

/// 간직하기 전에 창을 닫으면 다시 열 때 그 팝업부터 보이고, 확인란은 꺼져 있다.
#[test]
fn a_key_that_was_not_kept_is_shown_first_when_reopened() {
    let mut page = signed_in();
    page.press("settings.hub.pw_turn_on");
    page.write_new(LONG);
    page.press("settings.hub.on_confirm");
    page.worked();
    page.press("settings.hub.key_ack");
    let key = page.rig.key();
    let mut page = page.reopen();
    assert!(page.shows_a_key());
    page.press("settings.hub.done");
    assert!(page.shows_a_key(), "not acknowledged in this window");
    assert_eq!(page.rig.key(), key);
    page.keep();
    let mut page = page.reopen();
    assert!(!page.asks() && page.shows("settings.hub.pw_change"));
}

/// 나중에 확인된 키는 하던 일을 덮지 않고, 페이지로 돌아온 때 보인다.
#[test]
fn a_late_key_waits_for_what_is_being_done() {
    type Step = fn(&mut Page);
    let cases: [(&str, Step, Step); 4] = [
        (
            "another popup",
            |page| page.press("settings.hub.sign_out"),
            |page| page.press("settings.share.cancel"),
        ),
        (
            "the save screen",
            |page| page.press("settings.hub.save_here"),
            |page| {
                let title = crate::i18n::t_fmt("settings.hub.save_screen", "3");
                page.window.press_back(&title);
                page.turn();
            },
        ),
        (
            "the device name",
            |page| {
                let at = page.window.at("settings.hub.device_placeholder");
                page.window.click(at);
            },
            |page| {
                let at = page.window.at("settings.hub.pw_on");
                page.window.click(at);
                page.turn();
            },
        ),
        (
            "another page",
            |page| page.window.show_page(false),
            |page| {
                page.window.show_page(true);
                page.turn();
            },
        ),
    ];
    for (what, begin, end) in cases {
        let mut page = signed_in();
        begin(&mut page);
        page.turn();
        let listed = page::listed(page.rig.state()).expect("a list").clone();
        page.rig.run_keys(&listed, KeyInput::Enable(new(LONG)));
        page.show();
        assert!(!page.shows("settings.hub.key_title"), "{what}");
        end(&mut page);
        assert!(page.shows_a_key(), "{what}");
        assert_eq!(page.toasts, [], "{what}");
    }
}

/// 자리를 고르는 동안에는 끝낼 수 없다. 화면을 열 때의 키를 고른 자리에 쓰게 한다.
#[test]
fn the_key_is_saved_where_it_was_chosen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut page = signed_in();
    page.press("settings.hub.pw_turn_on");
    page.write_new(LONG);
    page.press("settings.hub.on_confirm");
    page.worked();
    let key = page.rig.key().expect("a key");
    for chosen in [false, true] {
        page.press("settings.hub.key_save");
        assert!(page.window.st.popups.is_open(FILE_PICKER_POPUP_ID));
        assert!(page.window.st.hub.is_saving_key());
        page.window.st.file_chooser.begin_at(
            "settings_hub_recovery_key",
            FileChooserMode::Save {
                default_name: "tasty-hub-recovery-key.txt".to_owned(),
            },
            vec!["txt".to_owned()],
            dir.path().to_owned(),
        );
        page.window.st.file_chooser.read_now_for_test();
        if chosen {
            page.window.press("filepicker.save.save_button");
            page.window.st.file_chooser.read_now_for_test();
            page.window.draw();
        } else {
            page.window.key(egui::Key::Escape);
        }
        assert!(!page.window.st.popups.is_open(FILE_PICKER_POPUP_ID));
        let asked = page.window.st.hub.take_asks().save_key;
        assert_eq!(asked.is_some(), chosen);
        if let Some((own, target)) = asked {
            assert_eq!(own, key);
            assert_eq!(
                target.path,
                dir.path().join_local("tasty-hub-recovery-key.txt")
            );
        }
        assert!(!page.window.st.hub.is_saving_key());
        assert!(page.shows_a_key());
    }
}

/// 복사는 보이는 키를 그 토스트와 함께 준다.
#[test]
fn copying_gives_the_key_that_is_shown() {
    let mut page = signed_in();
    page.press("settings.hub.pw_turn_on");
    page.write_new(LONG);
    page.press("settings.hub.on_confirm");
    page.worked();
    let key = page.rig.key().expect("a key");
    page.press("settings.hub.key_copy");
    let copied = page.window.st.hub.take_copied().expect("a copy");
    assert_eq!(copied, Copied::RecoveryKey(key.clone()));
    let (text, toast) = copied.text();
    let own = key.recovery_key().expect("a key").to_text();
    assert_eq!(text.as_str(), own.as_str());
    assert_eq!(toast, CopyToast::HubRecoveryKey);
    assert!(page.says(own.as_str()));
}

/// 로그인이 끝나면 적던 암호를 버린다. 새 키는 만료된 동안에도, 돌아온 뒤에도 보인다.
#[test]
fn an_ended_login_drops_what_was_typed_but_not_the_key() {
    let mut page = encrypted();
    page.press("settings.hub.pw_turn_off");
    page.write("settings.hub.pw_current", FIRST);
    page.rig.hub.end_login();
    page.window.st.hub.asks.refresh = true;
    page.turn();
    page.settled();
    assert!(!page.asks() && page.shows("settings.hub.expired"));
    assert!(page.window.st.hub.asking.is_none());

    let mut page = signed_in();
    page.press("settings.hub.pw_turn_on");
    page.write_new(LONG);
    page.press("settings.hub.on_confirm");
    page.worked();
    let key = page.rig.key();
    page.rig.hub.end_login();
    page.window.st.hub.asks.refresh = true;
    page.turn();
    page.settled();
    assert!(page.shows_a_key() && page.shows("settings.hub.expired"));
    assert!(key.is_some());
    assert_eq!(page.rig.key(), key);
    page.rig.hub.accept(OVERVIEW);
    page.rig.hub.accept(TOKEN);
    page.rig.sign_in();
    page.show();
    page.settled();
    assert!(page.shows_a_key());
}

/// 다음 실행은 잃은 키를 알리고, 거기서 새 키를 만들 수 있다. 취소하면 그 버튼으로 돌아간다.
#[test]
fn a_lost_key_leads_to_a_new_one() {
    let mut page = signed_in();
    page.press("settings.hub.pw_turn_on");
    page.write_new(FIRST);
    page.press("settings.hub.on_confirm");
    page.worked();
    page.rig.restart();
    let mut page = Page::open(page.rig);
    page.settled();
    assert!(!page.asks() && page.shows("settings.hub.key_gone_title"));
    assert_eq!(page.toasts, []);
    page.enter_first("settings.hub.pw_new_key");
    assert!(page.asks() && page.shows("settings.hub.new_key_desc"));
    page.key(egui::Key::Escape);
    page.window.draw();
    assert!(!page.asks() && page.is_on_first("settings.hub.pw_new_key"));

    page.enter_first("settings.hub.pw_new_key");
    page.write("settings.hub.pw_current", FIRST);
    page.key(egui::Key::Enter);
    page.worked();
    assert!(page.shows_a_key());
    page.keep();
    assert!(!page.shows("settings.hub.key_gone_title"));
}

/// 적은 암호는 창이 맡기는 부탁의 `Debug`에 나오지 않는다. 무슨 작업인지는 나온다.
#[test]
fn a_typed_passphrase_stays_out_of_debug() {
    let mut page = signed_in();
    page.press("settings.hub.pw_turn_on");
    page.write_new(LONG);
    page.window.press("settings.hub.on_confirm");
    let asks = page.window.st.hub.take_asks();
    assert!(asks.key.is_some());
    let shown = format!("{asks:?}");
    assert!(shown.contains("Enable"), "{shown}");
    assert!(!shown.contains(LONG), "{shown}");
}

/// 키보드로 닫은 팝업의 포커스는 떠난 페이지로 새지 않는다.
#[test]
fn a_waiting_focus_ends_with_the_page() {
    let mut page = encrypted();
    page.enter("settings.hub.pw_turn_off");
    page.write("settings.hub.pw_current", FIRST);
    page.window.key(egui::Key::Enter);
    let asks = page.window.st.hub.take_asks();
    assert!(asks.key.is_some());
    page.rig.ask(asks);
    page.worked();
    assert!(!page.asks());
    page.window.show_page(false);
    page.turn();
    page.window.show_page(true);
    page.turn();
    assert!(page.window.st.hub.focus.is_none());
}
