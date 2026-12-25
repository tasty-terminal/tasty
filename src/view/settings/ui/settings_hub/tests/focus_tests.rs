//! 팝업이 닫힌 뒤의 포커스.

use super::super::super::settings_share::tests::report;
use super::get_tests::GET;
use super::*;
use crate::app::settings::settings_share::ShareResult;

const CLEAR: &str = "DELETE /api/v1/me/settings/slots/1";

impl Page {
    /// 키보드로 `key` 버튼까지 가서 누른다.
    pub(super) fn enter(&mut self, key: &str) {
        for _ in 0..40 {
            if self.is_on(key) {
                self.window.key(egui::Key::Enter);
                self.turn();
                return;
            }
            self.window.key(egui::Key::Tab);
        }
        panic!("the keyboard does not reach {key}");
    }

    /// `key` 버튼에 포커스가 있다. 행마다 있는 버튼이면 마지막 것이다.
    pub(super) fn is_on(&mut self, key: &str) -> bool {
        let at = self.window.at(key);
        self.is_focused_at(at)
    }

    /// `key` 버튼 가운데 맨 위의 것에 포커스가 있다.
    pub(super) fn is_on_first(&mut self, key: &str) -> bool {
        let at = self.window.first_at(key);
        self.is_focused_at(at)
    }

    /// 키보드로 `key` 버튼 가운데 맨 위의 것까지 가서 누른다.
    pub(super) fn enter_first(&mut self, key: &str) {
        for _ in 0..40 {
            if self.is_on_first(key) {
                self.window.key(egui::Key::Enter);
                self.turn();
                return;
            }
            self.window.key(egui::Key::Tab);
        }
        panic!("the keyboard does not reach {key}");
    }

    fn is_focused_at(&self, at: egui::Pos2) -> bool {
        let ctx = &self.window.h.ctx;
        ctx.memory(|m| m.focused())
            .and_then(|id| ctx.read_response(id))
            .is_some_and(|focused| focused.rect.contains(at))
    }

    /// 왼쪽 목록에서 General의 다른 페이지를 고른다.
    fn go(&mut self, page: GeneralSubTab) {
        self.window.st.general_sub_tab = page;
        self.turn();
    }

    fn has_focus(&self) -> bool {
        self.window.h.ctx.memory(|m| m.focused()).is_some()
    }

    fn older_slot(&mut self) {
        let restored = self.rig.hub.stored(|stored| {
            let before = stored.slots[0].clone();
            stored.other_saves(0, &document("newer", ""));
            before
        });
        self.press("settings.hub.refresh");
        self.settled();
        self.rig.hub.stored(|stored| stored.slots[0] = restored);
        self.press("settings.hub.refresh");
        self.settled();
    }
}

/// 취소하거나 Esc로 닫으면 팝업을 연 버튼으로 돌아간다. 마우스로 닫았으면 옮기지 않는다.
#[test]
fn a_canceled_question_gives_the_focus_back_to_its_button() {
    let damaged = || {
        let mut page = Page::open(Rig::damaged_and_stuck());
        page.settled();
        page
    };
    let older = || {
        let mut page = signed_in();
        page.older_slot();
        page
    };
    let cases: [(&dyn Fn() -> Page, &str); 4] = [
        (&signed_in, "settings.hub.sign_out"),
        (&signed_in, "settings.hub.clear"),
        (&damaged, "settings.hub.forget"),
        (&older, "settings.hub.forget"),
    ];
    for (open, button) in cases {
        let mut page = open();
        page.enter(button);
        assert!(page.asks(), "{button}");
        page.enter("settings.share.cancel");
        assert!(!page.asks() && page.is_on(button), "{button}");

        page.enter(button);
        page.window.key(egui::Key::Escape);
        page.turn();
        assert!(!page.asks() && page.is_on(button), "{button}: Esc");

        page.press(button);
        page.window.key(egui::Key::Escape);
        page.turn();
        assert!(
            !page.asks() && page.is_on(button),
            "{button}: opened by mouse"
        );

        let mut page = open();
        page.enter(button);
        page.press("settings.share.cancel");
        assert!(!page.asks() && !page.is_on(button), "{button}: mouse");
    }
}

/// 받으려던 칸이 달라졌으면 저장 칸 위에서 알리고, 닫으면 그 칸의 버튼으로 간다. 그 버튼이 없어졌으면 새로 고침이다.
#[test]
fn closing_a_slot_that_moved_goes_back_to_its_button() {
    for (emptied, title, button) in [
        (false, "conflict", "settings.hub.get"),
        (true, "emptied", "settings.hub.refresh"),
    ] {
        let mut page = signed_in();
        let newer = document("newer", "");
        page.rig.hub.stored(|stored| match emptied {
            true => stored.set(0, None),
            false => stored.other_saves(0, &newer),
        });
        page.enter("settings.hub.get");
        page.until("the slot", |state| state.getting.is_none());
        let title = crate::i18n::t_fmt(&format!("settings.hub.{title}"), "1");
        assert!(page.says(&title), "{title}");
        assert_eq!(page.toasts, []);
        page.enter("settings.hub.unsure_close");
        assert!(!page.says(&title) && page.is_on(button), "{title}");
    }
}

/// 가져오기 화면에서 키보드로 돌아오면 그 칸의 "가져오기…"로 간다.
#[test]
fn going_back_from_a_slot_by_keyboard_returns_to_its_button() {
    let mut page = signed_in();
    page.enter("settings.hub.get");
    page.until("the slot", |state| state.getting.is_none());
    let ticket = page.window.ticket();
    page.window
        .finish(ticket, ShareResult::Imported(Ok(report())));
    assert!(!page.shows("settings.hub.refresh"));
    // 화면이 열리면 뒤로 가는 버튼에 포커스가 있다.
    page.window.key(egui::Key::Enter);
    page.turn();
    assert!(page.shows("settings.hub.refresh") && page.is_on("settings.hub.get"));
}

/// 로그아웃하면 그 버튼이 없어지고 "로그인…"이 포커스를 받는다.
#[test]
fn signing_out_by_keyboard_puts_the_focus_on_sign_in() {
    for keyboard in [true, false] {
        let mut page = signed_in();
        page.enter("settings.hub.sign_out");
        if keyboard {
            page.enter("settings.hub.sign_out_confirm");
        } else {
            page.press("settings.hub.sign_out_confirm");
        }
        page.until("the sign out", |state| {
            matches!(state.login, LoginState::SignedOut { .. })
        });
        assert!(!page.asks());
        assert_eq!(page.is_on("settings.hub.sign_in"), keyboard);
    }
}

/// 손상된 기록을 지우다 파일만 남았으면 같은 버튼으로, 다 지웠으면 "로그인…"으로 간다.
#[test]
fn deleting_the_record_by_keyboard_keeps_a_focus() {
    let mut page = Page::open(Rig::damaged_and_stuck());
    page.settled();
    page.enter("settings.hub.forget");
    page.enter("settings.hub.record_delete_ok");
    page.until("the record", |state| {
        matches!(state.forget, ForgetStep::FileKept(_))
    });
    assert!(!page.asks() && page.is_on("settings.hub.forget"));
    std::fs::remove_file(page.rig.record().with_extension("json.bak")).expect("a free name");
    page.enter("settings.hub.forget");
    page.enter("settings.hub.record_delete_ok");
    page.until("the record", |state| {
        matches!(state.login, LoginState::SignedOut { .. })
    });
    assert!(!page.asks() && page.is_on("settings.hub.sign_in"));
}

/// 목록을 다시 읽어 질문을 거뒀으면 다 읽은 뒤에 포커스를 준다. 그사이 페이지를 떠났으면 돌아와도 주지 않는다.
#[test]
fn the_focus_waits_until_the_list_was_read() {
    for leaves in [false, true] {
        let mut page = signed_in();
        page.enter("settings.hub.clear");
        assert!(page.asks());
        page.window.st.hub.asks.refresh = true;
        page.turn();
        assert!(!page.asks());
        if leaves {
            page.window.show_page(false);
            page.window.show_page(true);
        }
        page.settled();
        assert_eq!(page.is_on("settings.hub.clear"), !leaves);
    }
}

/// 로그아웃한 페이지의 알림을 닫으면 "로그인…"으로 간다.
#[test]
fn closing_a_notice_goes_to_the_first_button() {
    let mut page = signed_in();
    page.rig.hub.refuse(REVOKE, 500, "{}");
    page.rig.sign_out();
    page.show();
    assert!(page.shows("settings.hub.sign_out_left_title"));
    page.enter("settings.hub.unsure_close");
    assert!(!page.shows("settings.hub.sign_out_left_title"));
    assert!(page.is_on("settings.hub.sign_in"));
}

/// 이 페이지에서 키보드로 누른 것은 가져오기 / 내보내기의 뒤로 버튼과 관계없다.
#[test]
fn a_key_pressed_here_does_not_move_the_focus_of_the_file_screens() {
    for button in ["settings.hub.refresh", "settings.hub.get"] {
        let mut page = signed_in();
        page.go(GeneralSubTab::ImportExport);
        page.press("settings.share.export_button");
        assert!(page.shows("settings.share.export_screen"));
        assert!(!page.has_focus());

        page.go(GeneralSubTab::TastyHub);
        page.enter(button);
        page.until("the slot", |state| state.getting.is_none());
        page.settled();
        page.window.h.ctx.memory_mut(|m| m.stop_text_input());
        page.go(GeneralSubTab::ImportExport);
        assert!(page.shows("settings.share.export_screen") && !page.has_focus());
        page.window.key(egui::Key::Enter);
        assert!(page.shows("settings.share.export_screen"), "{button}");
    }
}

/// 가져오기 / 내보내기에서 키보드로 화면을 열면 뒤로 버튼이, 돌아오면 누른 버튼이 포커스를 받는다. 마우스로는 옮기지 않는다.
#[test]
fn the_file_screens_still_follow_the_keyboard() {
    let mut page = signed_in();
    page.enter("settings.hub.refresh");
    page.settled();
    page.go(GeneralSubTab::ImportExport);
    page.enter("settings.share.export_button");
    assert!(page.shows("settings.share.export_screen") && page.has_focus());
    page.window.key(egui::Key::Enter);
    assert!(!page.shows("settings.share.export_screen"));
    assert!(page.is_on("settings.share.export_button"));

    page.window.h.ctx.memory_mut(|m| m.stop_text_input());
    page.enter("settings.share.import_button");
    let ticket = page.window.choose_file();
    page.window
        .finish(ticket, ShareResult::Imported(Ok(report())));
    assert!(page.has_focus());
    page.window.key(egui::Key::Enter);
    assert!(page.is_on("settings.share.import_button"));
    page.press("settings.share.export_button");
    assert!(page.shows("settings.share.export_screen") && !page.has_focus());
}

/// 페이지를 떠나면 키보드로 눌렀다는 것도 잊는다.
#[test]
fn leaving_the_page_forgets_that_a_key_was_used() {
    for leaves in [false, true] {
        let mut page = signed_in();
        page.enter("settings.hub.clear");
        page.enter("settings.hub.clear_confirm");
        // 확인한 뒤 기다리던 포커스를 없애, 키보드로 눌렀다는 것만 남긴다.
        page.window.st.hub.focus = None;
        page.settled();
        page.until("the clear", |state| state.clearing.is_empty());
        page.settled();
        page.window.h.ctx.memory_mut(|m| m.stop_text_input());
        if leaves {
            page.go(GeneralSubTab::ImportExport);
            page.go(GeneralSubTab::TastyHub);
        }
        page.window.st.hub.focus_on(HubFocus::Refresh);
        page.window.draw();
        assert_eq!(page.is_on("settings.hub.refresh"), !leaves);
    }
}

/// 목록을 읽는 동안 사용자가 다른 칸으로 옮긴 포커스는 다 읽은 뒤에도 그대로다.
#[test]
fn a_waiting_focus_does_not_leave_the_field_the_user_went_to() {
    for moves in [false, true] {
        let mut page = signed_in();
        page.rig.hub.refuse(GET, 500, "{}");
        page.press("settings.hub.get");
        page.until("the slot", |state| state.getting.is_none());
        page.rig.hub.accept(GET);
        let (held, release) = page.rig.hub.hold(OVERVIEW);
        page.press("settings.hub.refresh");
        held.recv_timeout(std::time::Duration::from_secs(20))
            .expect("the request");
        page.enter("settings.hub.unsure_close");
        if moves {
            let mut at = page.window.at("settings.hub.device_set");
            at.x -= 100.0;
            page.window.h.click(&mut page.window.st, at);
            page.window.draw();
            assert!(page.has_focus());
        }
        let field = page.window.h.ctx.memory(|m| m.focused());
        drop(release);
        page.settled();
        page.window.draw();
        assert_eq!(page.is_on("settings.hub.get"), !moves);
        if moves {
            assert_eq!(page.window.h.ctx.memory(|m| m.focused()), field);
        }
    }
}

/// 비우기를 키보드로 확인하면 일이 끝나고 목록을 읽은 뒤에 포커스를 준다. 그동안에는 어느 버튼도 받지 않는다.
#[test]
fn the_focus_after_a_clear_waits_for_its_end() {
    let expired = |page: &mut Page| {
        page.rig.hub.end_login();
        page.rig
            .hub
            .refuse(CLEAR, 401, r#"{"code":"unauthorized"}"#);
    };
    let unread = |page: &mut Page| {
        let newer = document("newer", "");
        page.rig.hub.stored(|stored| stored.other_saves(0, &newer));
        page.rig.hub.refuse(OVERVIEW, 500, "{}");
    };
    type Prepare<'a> = &'a dyn Fn(&mut Page);
    let cases: [(&str, Prepare<'_>, &str); 5] = [
        ("cleared", &|_| (), "settings.hub.save_here"),
        (
            "failed",
            &|page| page.rig.hub.refuse(CLEAR, 500, "{}"),
            "settings.hub.clear",
        ),
        (
            "changed",
            &|page| {
                let newer = document("newer", "");
                page.rig.hub.stored(|stored| stored.other_saves(0, &newer));
            },
            "settings.hub.clear",
        ),
        ("unread", &unread, "settings.share.try_again"),
        ("expired", &expired, "settings.hub.sign_in_again"),
    ];
    for (name, prepare, button) in cases {
        for keyboard in [true, false] {
            let mut page = signed_in();
            prepare(&mut page);
            let (held, release) = page.rig.hub.hold(CLEAR);
            page.enter("settings.hub.clear");
            if keyboard {
                page.enter("settings.hub.clear_confirm");
            } else {
                page.press("settings.hub.clear_confirm");
            }
            held.recv_timeout(std::time::Duration::from_secs(20))
                .expect("the request");
            page.window.draw();
            assert!(!page.asks() && !page.has_focus(), "{name}");
            drop(release);
            page.until("the clear", |state| state.clearing.is_empty());
            page.settled();
            page.window.draw();
            assert_eq!(page.has_focus(), keyboard, "{name}");
            if name != "unread" {
                assert_eq!(page.is_on_first(button), keyboard, "{name}");
            } else if keyboard {
                // 이 버튼은 알림 아래에 있어 시험의 화면에서 잘린다. 눌러서 확인한다.
                let slots = &page.window.st.hub.state.slots;
                assert!(matches!(slots, SlotsState::Failed(_)), "{slots:?}");
                page.window.key(egui::Key::Enter);
                assert!(page.window.st.hub.asks.refresh, "{button}");
            }
        }
    }
}

/// 기록을 지운 뒤에는 그 행의 첫 버튼, 저장 칸 자리의 알림에서 지웠으면 새로 고침이다.
#[test]
fn the_focus_after_forgetting_the_account_goes_to_what_is_there() {
    for (from_row, button) in [
        (true, "settings.hub.save_here"),
        (false, "settings.hub.refresh"),
    ] {
        let mut page = signed_in();
        if from_row {
            page.older_slot();
        } else {
            page.rig.hub.stored(|stored| *stored = Default::default());
            page.press("settings.hub.refresh");
            page.settled();
            assert!(page.shows("settings.hub.missing_title"));
        }
        page.enter("settings.hub.forget");
        page.enter("settings.hub.forget_ok");
        page.settled();
        page.window.draw();
        assert!(!page.shows("settings.hub.forget"));
        assert!(page.is_on_first(button), "{button}");
    }
}

/// 정한 이름을 쓰지 못하면 그 알림이 보이도록 맨 위로 올린다. 포커스는 옮기지 않고, 새로 고침의 쓰기로는 올리지 않는다.
#[test]
fn a_name_that_was_not_written_shows_the_notice_at_the_top() {
    let mut page = signed_in();
    page.rig.record_cannot_be_written();
    page.window.st.hub.device = "desk".to_owned();
    page.window.draw();
    page.press("settings.hub.device_set");
    page.until("the name", |state| state.names_unsaved == 1);
    assert!(page.shows("settings.hub.record_unsaved_title"));
    assert_eq!(page.toasts, []);
    assert!(!page.window.st.hub.to_top);

    page.window.show_page(false);
    page.window.st.hub.asks.device_name = Some("lamp".to_owned().into());
    page.turn();
    page.until("the name", |state| state.names_unsaved == 2);
    assert!(!page.window.st.hub.to_top, "another page is shown");
    assert_eq!(page.toasts, []);
}
