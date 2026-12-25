//! 설정 창 전체를 그려 Tasty Hub 페이지를 누른다. 로그인 서비스는 진짜이고 Hub와 키 저장소는 가짜다.

mod focus_tests;
mod get_tests;
mod moved_tests;
mod open_popup_tests;
mod passphrase_tests;
mod recovery_tests;
mod save_tests;

use tasty_hub_account::KeyError;

use super::super::settings_share::tests::Window;
use super::super::t;
use super::*;
use crate::adapters::ui::ToastKind;
use crate::app::hub_account::tests::Rig;
use crate::app::hub_account::tests::fake::{OVERVIEW, REVOKE};
use crate::app::hub_account::tests::stored::{NAME, document};

struct Page {
    window: Window,
    rig: Rig,
    toasts: Vec<Toast>,
}

impl Page {
    fn open(rig: Rig) -> Self {
        let mut page = Self {
            window: Window::open_on(GeneralSubTab::TastyHub),
            rig,
            toasts: Vec::new(),
        };
        page.turn();
        page
    }

    /// 창이 낸 부탁을 서비스에 주고, 바뀐 상태를 그린다.
    fn turn(&mut self) {
        let asks = self.window.st.hub.take_asks();
        self.rig.ask(asks);
        self.show();
    }

    fn show(&mut self) {
        self.window.st.hub.accept(self.rig.state());
        let events = self.rig.events();
        self.toasts.extend(self.window.st.hub_toasts(&events));
        if let Some(document) = self.rig.document() {
            self.window.st.accept_hub_document(document);
        }
        for (screen, news) in self.rig.save_news() {
            self.window.st.hear_hub_save(screen, news);
        }
        self.window.draw();
    }

    fn until(&mut self, what: &str, done: impl Fn(&HubAccountState) -> bool) {
        self.rig.until(what, done);
        self.show();
    }

    fn settled(&mut self) {
        self.until("the page", |state| {
            use crate::app::hub_account::SlotsState;
            state.login != LoginState::Reading && state.slots != SlotsState::Loading
        });
    }

    fn press(&mut self, key: &str) {
        self.window.press(key);
        self.turn();
    }

    fn shows(&mut self, key: &str) -> bool {
        self.window.shows(key)
    }

    fn says(&mut self, words: &str) -> bool {
        self.window.texts().iter().any(|text| text.contains(words))
    }

    /// 창의 상태를 바꾸지 않고 이 상태만 보인다.
    fn show_state(&mut self, state: &HubAccountState) {
        self.window.st.hub.accept(state);
        self.window.draw();
    }

    fn asks(&self) -> bool {
        self.window.st.popups.is_open(QUESTION_POPUP_ID)
    }
}

fn signed_in() -> Page {
    let rig = Rig::signed_in();
    let work = document("work", "");
    rig.hub.stored(|stored| stored.other_saves(0, &work));
    let mut page = Page::open(rig);
    page.settled();
    page.toasts.clear();
    page
}

#[test]
fn opening_the_page_reads_the_login_once_and_shows_what_is_there() {
    let mut page = Page::open(Rig::new());
    page.settled();
    assert!(page.shows("settings.hub.sign_in") && page.shows("settings.hub.intro"));
    assert!(!page.window.st.hub.asks.open);

    let mut page = signed_in();
    assert!(page.says(NAME) && page.says("work") && page.says("2026-12-24"));
    assert!(!page.shows("settings.hub.sign_in"));
}

/// 로그인을 시작하면 브라우저를 여는 단계마다 화면이 바뀌고, 취소하면 까닭을 보인다.
#[test]
fn a_sign_in_shows_each_step() {
    let mut page = Page::open(Rig::new());
    page.settled();
    page.window.press("settings.hub.sign_in");
    let asks = page.window.st.hub.take_asks();
    let (number, address) = page.rig.ask(asks).expect("an address");
    page.show();
    assert!(page.shows("settings.hub.opening"));
    page.rig.service.browser_answered(number, false);
    page.show();
    assert!(page.shows("settings.hub.open_failed"));
    page.window.press("settings.hub.copy_address");
    assert_eq!(
        page.window.st.hub.take_copied(),
        Some(Copied::Address(address))
    );
    page.rig.service.browser_answered(number, true);
    page.show();
    assert!(page.shows("settings.hub.waiting") && !page.shows("settings.hub.open_failed"));
    page.press("settings.share.cancel");
    page.until("the end", |state| {
        matches!(state.sign_in, SignInState::Ended(_))
    });
    assert!(page.shows("settings.hub.canceled") && page.shows("settings.hub.sign_in"));
}

/// 로그아웃은 물은 뒤에 한다. Hub의 답을 기다리는 동안 팝업은 닫히지 않는다.
#[test]
fn signing_out_asks_and_waits_in_the_popup() {
    let mut page = signed_in();
    page.press("settings.hub.sign_out");
    assert!(page.asks() && page.rig.hub.count(REVOKE) == 0);
    page.press("settings.share.cancel");
    assert!(!page.asks());
    page.press("settings.hub.sign_out");
    page.window.key(egui::Key::Escape);
    page.turn();
    assert!(!page.asks() && page.rig.hub.count(REVOKE) == 0);

    let (held, release) = page.rig.hub.hold(REVOKE);
    page.rig.hub.refuse(REVOKE, 500, "{}");
    page.press("settings.hub.sign_out");
    page.press("settings.hub.sign_out_confirm");
    held.recv_timeout(std::time::Duration::from_secs(20))
        .expect("the request");
    assert!(!page.shows("settings.hub.signing_out"), "not at once");
    page.window.wait();
    assert!(page.shows("settings.hub.signing_out"));
    page.press("settings.share.cancel");
    page.window.key(egui::Key::Escape);
    page.turn();
    assert!(page.asks());
    drop(release);
    page.until("the sign out", |state| {
        matches!(state.login, LoginState::SignedOut { .. })
    });
    assert!(!page.asks());
    assert!(page.shows("settings.hub.sign_out_left_title") && page.shows("settings.hub.sign_in"));
    // 알림이 보이므로 토스트는 없다.
    assert_eq!(page.toasts, []);
    page.press("settings.hub.unsure_close");
    assert!(!page.shows("settings.hub.sign_out_left_title"));
}

/// 지우지 못한 까닭은 팝업에 보이고, 취소하면 페이지에 남지 않는다. 창이 닫힌 사이였으면 페이지에 남는다.
#[test]
fn a_failed_sign_out_is_told_where_it_was_asked() {
    let mut page = signed_in();
    let error = KeyError::Denied("the key store refused".to_owned());
    page.rig.store.state().delete_error = Some(error.clone());
    page.press("settings.hub.sign_out");
    page.press("settings.hub.sign_out_confirm");
    page.until("the failure", |state| {
        page::sign_out_failure(state).is_some()
    });
    assert!(page.asks() && page.shows("settings.hub.sign_out_failed"));
    assert!(page.says("the key store refused"));
    page.press("settings.share.cancel");
    assert!(!page.asks() && !page.shows("settings.hub.sign_out_failed"));

    page.press("settings.hub.sign_out");
    assert!(page.asks() && !page.shows("settings.hub.sign_out_failed"));
    page.window.press("settings.hub.sign_out_confirm");
    let asks = page.window.st.hub.take_asks();
    page.rig.ask(asks);
    page.rig.service.window_closed();
    page.rig.until("the failure", |state| {
        page::sign_out_failure(state).is_some()
    });
    let mut page = Page::open(page.rig);
    page.settled();
    assert!(!page.asks() && page.shows("settings.hub.sign_out_failed"));
    page.press("settings.share.try_again");
    assert!(page.asks());
    page.until("the failure", |state| {
        page::sign_out_failure(state).is_some()
    });
    assert!(page.asks() && page.shows("settings.hub.sign_out_failed"));
}

/// 다른 페이지를 보는 사이 끝난 일은 볼 곳을 토스트로 알린다.
#[test]
fn what_ends_while_another_page_is_shown_is_told_in_a_toast() {
    let mut page = signed_in();
    page.rig.hub.refuse(REVOKE, 500, "{}");
    page.window.st.hub.asks.sign_out = true;
    page.window.show_page(false);
    page.turn();
    page.until("the sign out", |state| {
        matches!(state.login, LoginState::SignedOut { .. })
    });
    let [(words, kind)] = &page.toasts[..] else {
        panic!("{:?}", page.toasts);
    };
    assert!(words.contains(t("settings.hub.sign_out_left_title")));
    assert_eq!(*kind, ToastKind::Warning);
}

/// 손상된 기록은 물은 뒤에 지운다. 파일을 옮기지 못한 까닭은 팝업이 아니라 페이지의 알림에 붙는다.
#[test]
fn a_damaged_record_is_deleted_after_asking() {
    let mut page = Page::open(Rig::damaged_and_stuck());
    page.settled();
    assert!(page.shows("settings.hub.record_title") && !page.shows("settings.hub.sign_in"));
    page.press("settings.hub.forget");
    assert!(page.asks());
    page.press("settings.hub.record_delete_ok");
    page.until("the record", |state| {
        matches!(state.forget, ForgetStep::FileKept(_))
    });
    assert!(!page.asks() && page.shows("settings.hub.record_title"));
    let ForgetStep::FileKept(words) = page.rig.state().forget.clone() else {
        panic!("{:?}", page.rig.state().forget);
    };
    assert!(page.says(&words[..10]), "{words}");
    // 자리가 생기면 같은 버튼이 파일만 옮긴다.
    std::fs::remove_file(page.rig.record().with_extension("json.bak")).expect("a free name");
    page.press("settings.hub.forget");
    page.press("settings.hub.record_delete_ok");
    page.until("the record", |state| {
        matches!(state.login, LoginState::SignedOut { .. })
    });
    assert!(!page.asks() && page.shows("settings.hub.sign_in"));
    assert_eq!(page.toasts.len(), 1);
    assert_eq!(page.toasts[0].0, t("settings.hub.forget_done"));
}

/// 항목을 지우지 못한 까닭은 팝업에만 있다. 창이 닫힌 사이였으면 페이지를 열 때 팝업부터 나온다.
#[test]
fn items_that_could_not_be_deleted_are_told_in_the_popup() {
    let mut page = Page::open(Rig::damaged_and_stuck());
    page.settled();
    page.rig.store.state().delete_error = Some(KeyError::Denied("refused by the store".to_owned()));
    page.press("settings.hub.forget");
    page.press("settings.hub.record_delete_ok");
    page.until("the failure", |state| {
        matches!(state.forget, ForgetStep::ItemsKept(_))
    });
    assert!(page.asks() && page.says("refused by the store"));
    page.press("settings.share.cancel");
    page.window.draw();
    assert!(!page.asks());

    page.press("settings.hub.forget");
    page.window.press("settings.hub.record_delete_ok");
    let asks = page.window.st.hub.take_asks();
    page.rig.ask(asks);
    page.rig.service.window_closed();
    page.rig.until("the failure", |state| {
        matches!(state.forget, ForgetStep::ItemsKept(_))
    });
    let mut page = Page::open(page.rig);
    page.settled();
    assert!(page.asks() && page.says("refused by the store"));
}

/// 만료와 읽기 실패의 화면에서 각각 다시 시작할 수 있다.
#[test]
fn an_expired_login_and_a_failed_read_have_a_way_on() {
    let mut page = signed_in();
    page.rig.hub.refuse(OVERVIEW, 429, "{}");
    page.press("settings.hub.refresh");
    page.settled();
    assert!(page.shows("settings.hub.load_failed") && page.says(NAME));
    page.rig.hub.accept(OVERVIEW);
    page.press("settings.share.try_again");
    page.settled();
    assert!(page.says("work"));
    page.rig.hub.end_login();
    page.press("settings.hub.refresh");
    page.settled();
    assert!(page.shows("settings.hub.expired") && page.shows("settings.hub.expired_desc"));
    assert!(page.shows("settings.hub.sign_in_again") && !page.says(NAME));
}

/// 로그인했는지 읽지 못한 까닭을 그대로 보이고, 저장 칸이 있다고 말하지 않는다.
#[test]
fn why_the_login_could_not_be_read_is_told() {
    let mut page = Page::open(Rig::new());
    page.settled();
    page.show_state(&HubAccountState {
        login: LoginState::Failed("the home folder is unknown".to_owned()),
        ..HubAccountState::default()
    });
    assert!(page.shows("settings.hub.login_unread_title") && page.says("home folder is unknown"));
    assert!(page.shows("settings.hub.login_unread_body"));
    assert!(!page.shows("settings.hub.load_failed") && !page.shows("settings.hub.sign_in"));
    page.window.press("settings.share.try_again");
    assert!(page.window.st.hub.asks.open);
}

#[test]
fn a_typed_device_name_is_compared_without_the_spaces_around_it() {
    use HubDeviceCheck::{BadCharacters, Ready, Same, TooLong};
    let long = "a".repeat(65);
    for (typed, saved, expected) in [
        ("", "", Same),
        ("  ", "", Same),
        (" desk ", "desk", Same),
        ("desk", "", Ready),
        ("", "desk", Ready),
        ("a\tb", "", BadCharacters),
        (&long, "", TooLong),
    ] {
        assert_eq!(device_check(typed, saved), expected, "{typed:?} {saved:?}");
    }
}

/// 적는 중인 이름은 다른 상태가 바뀌어도 남는다. 손대지 않은 칸은 저장된 이름을 따른다.
#[test]
fn a_name_being_typed_is_kept() {
    let mut hub = HubState::default();
    let named = |name: &str| HubAccountState {
        device_name: name.to_owned().into(),
        ..HubAccountState::default()
    };
    assert!(hub.accept(&named("desk")));
    assert_eq!(hub.device, "desk");
    hub.device = "lap".to_owned();
    assert!(hub.accept(&named("other")));
    assert_eq!(hub.device, "lap");
    assert!(!hub.accept(&named("other")));
}

const CLEAR: &str = "DELETE /api/v1/me/settings/slots/1";

/// 비우기는 무엇이 있는지 보이며 물은 뒤에 한다. 비우는 동안 그 줄에는 버튼이 없다.
#[test]
fn a_slot_is_cleared_after_asking() {
    let mut page = signed_in();
    page.press("settings.hub.clear");
    assert!(page.asks() && page.shows("settings.hub.clear_body"));
    page.press("settings.share.cancel");
    assert!(!page.asks() && page.rig.hub.count(CLEAR) == 0);

    let (held, release) = page.rig.hub.hold(CLEAR);
    page.press("settings.hub.clear");
    page.press("settings.hub.clear_confirm");
    assert!(!page.asks());
    held.recv_timeout(std::time::Duration::from_secs(20))
        .expect("the request");
    assert!(!page.shows("settings.hub.clear") && !page.shows("settings.hub.clearing"));
    page.window.wait();
    assert!(page.shows("settings.hub.clearing"));
    drop(release);
    page.until("the slot", |state| state.clearing.is_empty());
    page.settled();
    assert!(!page.says("work") && !page.shows("settings.hub.clear"));
    assert_eq!(page.toasts.len(), 1);
    assert_eq!(page.toasts[0].1, ToastKind::Success);
}

/// 팝업이 보인 목록이 더는 최신이 아니면 닫힌다. 그 답으로 새 목록의 칸을 비우지 않는다.
#[test]
fn a_question_about_an_old_list_is_withdrawn() {
    let mut page = signed_in();
    page.press("settings.hub.clear");
    assert!(page.asks());
    page.window.st.hub.asks.refresh = true;
    page.turn();
    page.settled();
    assert!(!page.asks() && page.shows("settings.hub.clear"));
    assert_eq!(page.rig.hub.count(CLEAR), 0);
}

/// 알림은 포커스가 있고 덮이지 않은 창에 그려졌을 때만 본 것이다. 닫으면 사라진다.
#[test]
fn a_result_is_seen_only_on_an_uncovered_page() {
    let mut page = signed_in();
    page.rig.hub.refuse(CLEAR, 429, "{}");
    page.press("settings.hub.clear");
    page.press("settings.hub.clear_confirm");
    page.rig
        .until("the result", |state| !state.results.is_empty());
    assert_eq!(page.toasts, []);
    let id = page.rig.state().results[0].id;
    let mut hub = HubState::default();
    std::mem::swap(&mut hub, &mut page.window.st.hub);
    hub.accept(page.rig.state());
    page.window.st.hub = hub;
    page.window.st.hub.ask(Question::SignOut);
    page.window.draw();
    assert!(page.window.st.hub.asks.saw.results.is_empty(), "covered");
    page.press("settings.share.cancel");
    page.window.draw();
    assert!(page.window.st.hub.asks.saw.results.contains(&id));
    assert!(page.says("Couldn't confirm that the slot was cleared"));
    page.press("settings.hub.unsure_close");
    assert!(!page.says("Couldn't confirm that the slot was cleared"));
}

/// 칸의 지금 내용도 같은 기준으로 본 것이고, 본 목록의 번호와 함께 알린다.
#[test]
fn a_row_is_seen_only_on_an_uncovered_page() {
    let mut page = signed_in();
    let number = page::listed(page.rig.state()).expect("a list").number;
    page.window.st.hub.take_asks();
    page.window.st.hub.ask(Question::SignOut);
    page.window.draw();
    assert!(page.window.st.hub.asks.saw_rows.is_empty(), "covered");
    page.press("settings.share.cancel");
    page.window.draw();
    let seen = page.window.st.hub.take_asks().saw_rows;
    assert_eq!(Vec::from_iter(seen), [1, 2, 3].map(|n| (number, n)));
}

/// 만료된 페이지에는 충돌을 그리지 않는다. 그 말을 본문이 대신한다.
#[test]
fn a_conflict_that_is_held_is_not_drawn_while_signed_out() {
    let mut page = signed_in();
    let mut state = page.rig.state().clone();
    state.conflict = Some(tasty_ui_widgets::HubConflict::default());
    page.show_state(&state);
    assert!(page.shows("settings.hub.op_conflict"));
    state.results = [
        HubResultKind::ClearUnsure(tasty_ui_widgets::HubReason::Server),
        HubResultKind::ImportFailed(tasty_ui_widgets::ShareImportCause::Changed),
        HubResultKind::NotApplied(vec!["Folders".to_owned()]),
    ]
    .into_iter()
    .zip(1..)
    .map(|(kind, id)| tasty_ui_widgets::HubResult {
        id,
        slot: None,
        kind,
    })
    .collect();
    let clear = "Couldn't confirm that the slot was cleared";
    page.show_state(&state);
    assert!(page.says(clear));
    // 다시 로그인해 목록을 읽기 전에도 같다.
    state.returning = true;
    page.show_state(&state);
    assert!(!page.says(clear) && !page.shows("settings.hub.op_conflict"));
    assert!(page.shows("settings.share.not_applied"));

    // 적용하지 않은 값이 있다는 알림이 위에 있으면 설정이 그대로라고 하지 않는다.
    state.login = LoginState::Expired { unsure: false };
    page.show_state(&state);
    assert!(!page.says(clear) && !page.shows("settings.hub.op_conflict"));
    assert!(page.shows("settings.share.not_applied"));
    assert!(page.shows("settings.hub.expired_unsure"));
    state.results.pop();
    page.show_state(&state);
    assert!(page.shows("settings.share.import_failed"));
    assert!(page.shows("settings.hub.expired_desc"));
    state.login = LoginState::Expired { unsure: true };
    page.show_state(&state);
    assert!(page.shows("settings.hub.expired_unsure"));
}

#[test]
fn a_page_without_the_focus_shows_but_does_not_count_as_seen() {
    let mut hub = HubState::default();
    let mut state = HubAccountState {
        login: LoginState::SignedOut { key_store: None },
        ..HubAccountState::default()
    };
    state.notices.link_left = true;
    hub.opened = true;
    hub.accept(&state);
    let theme = crate::theme::theme();
    for (focused, covered, seen) in [
        (false, false, false),
        (true, true, false),
        (true, false, true),
    ] {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            focused,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(700.0, 600.0),
            )),
            ..egui::RawInput::default()
        };
        let mut out = ctx.run_ui(input, |ui| hub.draw(ui, &theme, covered));
        out.textures_delta.clear();
        assert_eq!(hub.take_asks().saw.link_left, seen, "{focused} {covered}");
    }
}

/// 창을 다시 열면 남은 항목을 다시 지워 본다. 그 부탁이 나가기 전의 알림은 그리지도 않고 본 것으로 세지도 않는다.
#[test]
fn a_notice_about_items_waits_until_they_were_tried_again() {
    use crate::app::hub_account::ItemsLeft;
    use tasty_hub_account::{LeftItems, RecordWrite};
    let mut state = HubAccountState {
        login: LoginState::SignedOut { key_store: None },
        ..HubAccountState::default()
    };
    state.notices.link_left = true;
    state.notices.items_left = Some(ItemsLeft {
        items: LeftItems {
            login: true,
            key: false,
            key_unmarked: false,
        },
        reason: KeyError::Denied("refused".to_owned()),
        record: RecordWrite::Written,
    });
    let mut hub = HubState::default();
    hub.accept(&state);
    let theme = crate::theme::theme();
    let ctx = egui::Context::default();
    for (opens, seen) in [(true, false), (false, true)] {
        let input = egui::RawInput {
            focused: true,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(700.0, 900.0),
            )),
            ..egui::RawInput::default()
        };
        let mut out = ctx.run_ui(input, |ui| hub.draw(ui, &theme, false));
        out.textures_delta.clear();
        let asks = hub.take_asks();
        assert_eq!(asks.open, opens);
        assert!(asks.saw.link_left, "the page was drawn");
        assert_eq!(asks.saw.items_left, seen);
    }
}

/// 옛 내용을 준 칸에는 기록을 지우는 길만 있고, 확인하면 지금 내용을 받아들인다.
#[test]
fn an_older_slot_is_taken_after_forgetting_the_record() {
    let mut page = signed_in();
    let restored = page.rig.hub.stored(|stored| {
        let before = stored.slots[0].clone();
        stored.other_saves(0, &document("newer", ""));
        before
    });
    page.press("settings.hub.refresh");
    page.settled();
    assert!(page.says("newer"));
    page.rig.hub.stored(|stored| stored.slots[0] = restored);
    page.press("settings.hub.refresh");
    page.settled();
    assert!(!page.shows("settings.hub.clear") && page.shows("settings.hub.forget"));
    page.press("settings.hub.forget");
    assert!(page.asks() && page.shows("settings.hub.forget_title"));
    assert!(page.shows("settings.hub.forget_now_plain"));
    page.press("settings.hub.forget_ok");
    assert!(!page.asks());
    page.settled();
    assert!(!page.shows("settings.hub.forget") && page.shows("settings.hub.clear"));
    assert_eq!(page.toasts.len(), 1);
    assert_eq!(page.toasts[0].0, t("settings.hub.forget_done"));
}

/// 다른 기기가 먼저 바꿨으면 새 목록과 함께 알린다. 다른 페이지에 있으면 토스트가 볼 곳을 말한다.
#[test]
fn a_refused_clear_is_told_with_the_new_list() {
    for here in [true, false] {
        let mut page = signed_in();
        let newer = document("newer", "");
        page.rig.hub.stored(|stored| stored.other_saves(0, &newer));
        page.press("settings.hub.clear");
        page.window.press("settings.hub.clear_confirm");
        page.window.show_page(here);
        page.turn();
        page.until("the slot", |state| state.clearing.is_empty());
        page.settled();
        assert_eq!(page.toasts.len(), usize::from(!here));
        page.window.show_page(true);
        assert!(page.shows("settings.hub.op_conflict"));
        assert!(page.shows("settings.hub.op_conflict_desc") && page.says("newer"));
        assert_eq!(page.rig.hub.count(CLEAR), 1);
    }
}
