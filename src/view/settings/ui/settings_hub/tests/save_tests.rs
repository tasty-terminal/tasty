//! 저장 칸에 저장하는 화면. 저장할 설정을 만드는 일은 시험이 준 결과로 대신한다.

use tasty_hub_account::ReadError;
use tasty_ui_widgets::share_sections;

use super::*;
use crate::app::hub_account::tests::save_tests::{hidden_documents, made, made_with_a_loss};
use crate::app::hub_account::tests::stored::section;
use crate::app::hub_account::{Made, SaveAsk, SaveNews, SlotsState};
use crate::i18n::t_fmt;

const SAVE: &str = "PUT /api/v1/me/settings/slots/1";
const OPEN: &str = "settings.hub.save_here";
const SEND: &str = "settings.hub.save_action";

impl Page {
    /// 첫 칸의 저장 화면을 연다. 행마다 버튼이 있어 맨 위의 것을 누른다.
    fn open_save(&mut self) {
        let at = self.window.first_at(OPEN);
        self.window.click(at);
        self.turn();
        assert!(self.saves());
    }

    fn save_title() -> String {
        t_fmt("settings.hub.save_screen", "1")
    }

    /// 저장 화면이 보인다.
    fn saves(&mut self) -> bool {
        self.window.texts().contains(&Self::save_title())
    }

    fn save(&self) -> &save::Save {
        let save = self.window.st.hub.save.as_ref();
        save.expect("a save screen")
    }

    /// 맡긴 저장에 만든 설정을 준다.
    fn makes(&mut self, made: Made) {
        self.rig.made(made);
        self.turn();
    }

    fn save_ends(&mut self) {
        self.until("the save", |state| state.saving.is_empty());
        self.settled();
    }

    fn sent(&self) -> usize {
        self.rig.hub.count(SAVE)
    }

    fn leave(&mut self) {
        self.window.show_page(false);
        self.turn();
    }

    fn come_back(&mut self) {
        self.window.show_page(true);
        self.turn();
    }
}

fn numbered(key: &str) -> String {
    t_fmt(key, "1")
}

/// 화면은 모든 섹션과 칸의 지금 이름으로 열린다. 저장하면 토스트로 알리고 저장 칸으로 돌아간다.
#[test]
fn a_slot_is_saved_from_its_screen() {
    let mut page = signed_in();
    page.open_save();
    let form = &page.save().form;
    assert_eq!(form.name, "work");
    assert!(form.selected.iter().map(String::as_str).eq({
        let mut all: Vec<_> = share_sections().collect();
        all.sort_unstable();
        all
    }));
    let (held, release) = page.rig.hub.hold(SAVE);
    page.press(SEND);
    page.makes(Made::Ready(made()));
    held.recv_timeout(std::time::Duration::from_secs(20))
        .expect("the request");
    page.window.wait();
    assert!(page.shows("settings.hub.saving") && page.saves());
    // 저장하는 동안 화면을 나가지 않는다.
    page.window.press_back(&Page::save_title());
    page.turn();
    assert!(page.saves());
    drop(release);
    page.save_ends();
    assert!(!page.saves() && page.says("mine"));
    let saved = (numbered("settings.hub.saved"), ToastKind::Success);
    assert_eq!(page.toasts, [saved]);
    assert_eq!(page.sent(), 1);
}

/// 저장하지 않은 편집은 저장을 누를 때 정리한다. 취소하면 고른 것과 함께 화면에 남는다.
#[test]
fn unsaved_edits_are_settled_before_a_save() {
    let mut page = signed_in();
    page.open_save();
    page.window.edit();
    page.press(SEND);
    assert!(page.window.asks() && page.shows("settings.hub.unsaved_body"));
    page.enter("settings.share.cancel");
    assert!(!page.window.asks() && page.saves() && page.is_on(SEND));
    assert_eq!(page.rig.service.take_makes().len(), 0);
    // 키보드로 눌렀고 마우스로 취소했으면 옮기지 않는다.
    page.enter(SEND);
    page.press("settings.share.cancel");
    assert!(page.saves() && !page.is_on(SEND));
    page.press(SEND);
    page.window.key(egui::Key::Escape);
    page.turn();
    assert!(!page.window.asks() && page.is_on(SEND), "Esc");
    page.press(SEND);
    page.press("settings.share.unsaved_discard");
    page.makes(Made::Ready(made()));
    page.save_ends();
    assert!(!page.window.edited());
    assert_eq!((page.sent(), page.toasts.len()), (1, 1));
}

/// 저장하지 않은 편집을 묻는 동안 저장 화면이 사라지면 질문도 거둔다.
#[test]
fn a_question_about_edits_goes_with_its_save_screen() {
    let mut page = signed_in();
    page.open_save();
    page.window.edit();
    page.press(SEND);
    assert!(page.window.asks());
    page.rig.sign_out();
    page.show();
    assert!(!page.window.asks() && !page.saves());
    assert!(page.window.edited(), "the edits stay");
    assert_eq!(page.rig.service.take_makes().len(), 0);
}

/// 사라지는 값은 저장 화면 위에서 묻는다. 취소하면 그 화면에 남고, 목록이 새로 와도 질문은 닫히지 않는다.
#[test]
fn values_that_get_lost_are_asked_about_over_the_screen() {
    let mut page = signed_in();
    page.open_save();
    page.press(SEND);
    page.makes(Made::Ready(made_with_a_loss()));
    assert!(page.asks() && page.shows("settings.hub.loss_body_none"));
    page.enter("settings.share.cancel");
    assert!(!page.asks() && page.saves() && page.is_on(SEND));
    assert_eq!(page.sent(), 0);

    page.press(SEND);
    page.makes(Made::Ready(made_with_a_loss()));
    page.window.key(egui::Key::Escape);
    page.turn();
    assert!(!page.asks() && page.saves() && page.is_on(SEND), "Esc");

    page.press(SEND);
    page.makes(Made::Ready(made_with_a_loss()));
    page.window.st.hub.asks.refresh = true;
    page.turn();
    page.settled();
    assert!(page.asks());
    // 질문의 제목과 버튼 가운데 버튼이 마지막이다.
    page.press(SEND);
    page.save_ends();
    assert!(!page.asks() && !page.saves());
    assert_eq!((page.sent(), page.toasts.len()), (1, 1));
}

/// 내용을 보일 수 없는 칸도 저장 화면 위에서 묻는다. 취소하면 고른 것과 적은 이름이 남는다.
#[test]
fn a_slot_that_cannot_be_shown_is_asked_about_over_the_screen() {
    let title = t_fmt("settings.hub.replace_title", "1");
    for hidden in hidden_documents() {
        let mut page = signed_in();
        page.rig.hub.stored(|stored| stored.other_saves(0, &hidden));
        page.window.st.hub.asks.refresh = true;
        page.turn();
        page.settled();
        page.open_save();
        let form = page.save().form.clone();
        page.press(SEND);
        page.makes(Made::Ready(made()));
        assert!(page.asks() && page.says(&title));
        assert!(page.shows("settings.hub.replace_body"));
        assert!(page.is_on("settings.share.cancel"));
        page.enter("settings.share.cancel");
        assert!(!page.asks() && page.saves() && page.is_on(SEND));
        assert_eq!((page.sent(), &page.save().form), (0, &form));

        page.press(SEND);
        page.makes(Made::Ready(made()));
        assert!(page.asks(), "it asks again");
        page.press("settings.hub.loss_confirm");
        page.save_ends();
        assert!(!page.asks() && !page.saves());
        assert_eq!(page.sent(), 1);
    }
}

/// 질문은 창 위아래에 여백을 남긴다. 다 들어가지 않으면 사이만 스크롤하고, 창 크기가 바뀌면 다시 맞춘다.
#[test]
fn a_question_stays_inside_the_window() {
    let theme = tasty_themes::mocha_fallback();
    let gap = theme.spacing_lg.value();
    let bar = theme.titlebar_height.value();
    let mut page = signed_in();
    page.open_save();
    page.press(SEND);
    page.makes(Made::Ready(made_with_a_loss()));
    let rect = |page: &Page| {
        let shown = page.window.st.popups.visible_rect(QUESTION_POPUP_ID);
        shown.expect("a question")
    };
    let whole = rect(&page);
    for height in [300.0, 220.0, 600.0] {
        page.window.h.size.y = height;
        page.window.draw();
        page.window.draw();
        let now = rect(&page);
        let room = height - bar - 2.0 * gap;
        assert!(
            (now.height() - whole.height().min(room)).abs() < 1.0,
            "{height}: {now:?}"
        );
        assert!(
            now.top() >= bar + gap - 1.0 && now.bottom() <= height - gap + 1.0,
            "{height}: {now:?}"
        );
        for key in ["settings.share.cancel", SEND] {
            let at = page.window.at(key);
            assert!(now.contains(at), "{height}: {key} {at:?} {now:?}");
        }
    }
}

/// 다른 페이지를 보는 동안 물을 것이 생기면 돌아왔을 때 묻는다.
#[test]
fn a_question_waits_for_the_page() {
    let mut page = signed_in();
    page.open_save();
    page.press(SEND);
    page.leave();
    page.makes(Made::Ready(made_with_a_loss()));
    assert!(!page.asks());
    assert_eq!(page.toasts, []);
    page.come_back();
    page.window.draw();
    assert!(page.asks() && page.saves());
    assert_eq!(page.sent(), 0);
}

/// 다른 기기가 먼저 바꿨으면 최신 칸으로 다시 그린다. 고른 것과 적은 이름은 남고 포커스는 저장 버튼에 두지 않는다.
#[test]
fn a_slot_that_changed_is_shown_again_with_the_choice() {
    let mut page = signed_in();
    page.open_save();
    let form = page.save().form.clone();
    let overlay = section("overlay", "linux", "[overlay]\ntoast_duration_ms = 200");
    let newer = document("newer", &overlay);
    page.rig.hub.stored(|stored| stored.other_saves(0, &newer));
    page.press(SEND);
    page.makes(Made::Ready(made()));
    page.save_ends();
    assert!(page.saves() && page.says(&numbered("settings.hub.conflict")));
    assert!(page.shows("settings.hub.conflict_desc") && page.says("newer"));
    assert!(page.save().form == form && !page.is_on(SEND));
    assert_eq!(page.toasts, []);
    // 새로 보인 칸을 확인했으므로 이번에는 저장된다.
    page.press(SEND);
    page.makes(Made::Ready(made()));
    page.save_ends();
    assert!(!page.saves());
    assert_eq!(page.toasts.len(), 1);
}

/// 되었는지 모르면 새로 고침이 화면을 닫고 목록을 다시 읽는다. 고른 것으로 스스로 다시 보내지 않는다.
#[test]
fn a_save_that_is_not_known_can_be_checked() {
    let mut page = signed_in();
    page.rig.hub.refuse(SAVE, 500, "{}");
    page.open_save();
    page.press(SEND);
    page.makes(Made::Ready(made()));
    page.save_ends();
    assert!(page.saves() && page.shows("settings.hub.save_failed"));
    let sent = page.sent();
    page.press("settings.hub.refresh");
    page.settled();
    assert!(!page.saves() && page.says("work"));
    assert_eq!((page.sent(), page.toasts.len()), (sent, 0));
    // 이미 본 알림은 저장 칸 위에 되풀이하지 않는다.
    assert!(!page.shows("settings.hub.save_failed"));
}

/// 저장할 수 없는 섹션은 선택에서 빠지고, 다시 누르기 전에는 저장하지 않는다.
#[test]
fn a_section_that_cannot_be_saved_is_deselected() {
    let mut page = signed_in();
    page.open_save();
    page.press(SEND);
    let all = page.save().form.selected.len();
    page.makes(Made::LeftOut(vec!["overlay".to_owned()]));
    assert!(page.shows("settings.share.list_updated"));
    let selected = &page.save().form.selected;
    assert!(selected.len() == all - 1 && !selected.contains("overlay"));
    assert_eq!(page.sent(), 0);
}

/// 로그인이 바뀌면 고른 것과 질문을 버린다. 다시 로그인해도 되살아나지 않는다.
#[test]
fn signing_out_closes_the_save_screen_and_its_question() {
    for asks in [false, true] {
        let mut page = signed_in();
        page.open_save();
        if asks {
            page.press(SEND);
            page.makes(Made::Ready(made_with_a_loss()));
        }
        assert_eq!(page.asks(), asks);
        page.rig.sign_out();
        page.show();
        assert!(!page.asks() && !page.saves() && page.window.st.hub.save.is_none());
        page.rig.sign_in();
        page.settled();
        assert!(!page.asks() && !page.saves() && page.says("work"));
        assert_eq!(page.sent(), 0);
    }
}

/// 키 저장소가 막히면 그 안내를 보이고 저장 화면은 뒤에 둔다. 다시 읽으면 고른 것과 함께 돌아온다.
#[test]
fn a_blocked_key_store_is_told_in_front_of_the_screen() {
    for left in [false, true] {
        let mut page = signed_in();
        page.open_save();
        let error = KeyError::Denied("the key store refused".to_owned());
        let (_held, release) = page.rig.hub.hold(OVERVIEW);
        page.window.st.hub.asks.refresh = true;
        page.turn();
        page.press(SEND);
        page.rig.fail_the_read(ReadError::KeyStore(error));
        drop(release);
        page.show();
        assert!(!page.saves() && page.says("the key store refused"));
        if left {
            page.leave();
            assert_eq!(page.toasts.len(), 1);
            page.come_back();
            assert!(page.window.st.hub.save.is_none());
        }
        page.window.st.hub.asks.refresh = true;
        page.turn();
        page.settled();
        let title = numbered("settings.hub.not_saved");
        assert!(page.says(&title) && !page.says("the key store refused"));
        assert_eq!(page.saves(), !left);
        assert_eq!(page.sent(), 0);
    }
}

/// 저장 화면이 저장 칸을 덮은 동안 끝난 다른 일은 토스트로 알린다. 저장 화면의 일은 화면이 말한다.
#[test]
fn what_ends_behind_the_save_screen_is_told_in_a_toast() {
    let mut page = signed_in();
    page.open_save();
    let told = |page: &Page| page.window.st.hub_toasts(&[HubEvent::Conflict]).len();
    assert_eq!(told(&page), 1);
    page.window.press_back(&Page::save_title());
    page.turn();
    assert_eq!(told(&page), 0);
}

/// 창을 닫았다 다시 열면 저장하는 칸은 행에 보인다. 앞 창의 화면이 들을 말은 새 화면에 가지 않는다.
#[test]
fn a_new_window_shows_the_save_that_goes_on() {
    let mut page = signed_in();
    page.open_save();
    let old = page.save().number;
    page.press(SEND);
    page.rig.service.window_closed();
    let mut page = Page::open(page.rig);
    page.settled();
    page.window.wait();
    assert!(!page.saves() && page.shows("settings.hub.saving"));
    let at = page.window.first_at(OPEN);
    page.window.click(at);
    page.turn();
    assert!(!page.saves(), "the first slot is busy");
    page.window.st.hear_hub_save(old, SaveNews::Close);
    page.makes(Made::Ready(made()));
    page.save_ends();
    assert!(page.says("mine"));
    page.open_save();
    assert_ne!(page.save().number, old);
    page.window.st.hear_hub_save(old, SaveNews::Close);
    assert!(page.saves());
}

/// 화면을 나오면 연 버튼으로 돌아간다. 마우스로 나왔거나 다른 페이지에 다녀왔으면 포커스를 옮기지 않는다.
#[test]
fn leaving_the_screen_gives_the_focus_back_to_the_row() {
    let mut page = signed_in();
    page.enter_first(OPEN);
    assert!(page.saves());
    // 화면을 열면 뒤로 버튼에 포커스가 있다.
    page.window.key(egui::Key::Enter);
    page.turn();
    assert!(!page.saves() && page.is_on_first(OPEN));

    page.open_save();
    page.window.press_back(&Page::save_title());
    page.turn();
    assert!(!page.saves() && !page.is_on_first(OPEN), "mouse");

    page.enter_first(OPEN);
    page.leave();
    page.come_back();
    assert!(page.saves(), "the choice stays");
    page.window.press_back(&Page::save_title());
    page.turn();
    assert!(!page.is_on_first(OPEN));
}

/// 저장하다 로그인이 만료되면 저장 화면이 사라지고 "다시 로그인…"이 포커스를 받는다. 마우스로 눌렀거나 다른 페이지로 갔으면
/// 옮기지 않고, 키보드로 눌렀다는 표시도 남지 않는다.
#[test]
fn a_login_that_ends_while_saving_puts_the_focus_on_signing_in_again() {
    const AGAIN: &str = "settings.hub.sign_in_again";
    for how in ["keyboard", "mouse", "left"] {
        let mut page = signed_in();
        page.open_save();
        if how == "mouse" {
            page.press(SEND);
        } else {
            page.enter(SEND);
        }
        page.rig.hub.end_login();
        page.rig.hub.refuse(SAVE, 401, r#"{"code":"unauthorized"}"#);
        page.makes(Made::Ready(made()));
        if how == "left" {
            page.leave();
        }
        page.until("the expiry", |state| {
            matches!(state.login, LoginState::Expired { .. })
        });
        if how == "left" {
            page.come_back();
        }
        page.window.draw();
        assert!(!page.saves() && page.shows(AGAIN));
        assert_eq!(page.is_on(AGAIN), how == "keyboard", "{how}");
        assert!(page.window.st.hub.focus.is_none(), "{how}");
        // 남은 표시가 있으면 다음 부탁이 포커스를 옮긴다.
        page.window.h.ctx.memory_mut(|m| m.stop_text_input());
        page.window.st.hub.focus_on(HubFocus::SignIn);
        page.window.draw();
        assert!(!page.is_on(AGAIN), "{how}");
    }
}

/// 받는 중에 저장 화면을 열면 받던 칸은 버린다. 늦게 와도 저장 화면을 덮지 않는다.
#[test]
fn opening_the_save_screen_drops_a_slot_on_its_way() {
    let mut page = signed_in();
    page.rig
        .hub
        .stored(|stored| stored.other_saves(1, &document("two", "")));
    page.press("settings.hub.refresh");
    page.settled();
    let (held, release) = page.rig.hub.hold(get_tests::GET);
    let at = page.window.first_at("settings.hub.get");
    page.window.click(at);
    page.turn();
    held.recv_timeout(std::time::Duration::from_secs(20))
        .expect("the request");
    page.window.st.hub.open_save(2);
    page.turn();
    assert_eq!(page.rig.state().getting, None);
    drop(release);
    page.window.wait();
    page.turn();
    assert!(page.window.st.hub.get.is_none());
    assert!(page.says(&t_fmt("settings.hub.save_screen", "2")));
}

/// 사라지는 값은 이 앱이 아는 설정이면 이름으로 말한다. 문서에만 있는 글은 화면에 옮기지 않는다.
#[test]
fn only_known_settings_are_named_as_lost() {
    use tasty_settings_share::desktop_target;
    use tasty_settings_share::doc::{Document, Platform, SectionKind};
    let lost = |body: &str| {
        let text = document("old", &section("general", "macos", body));
        let old = Document::parse(&text).expect("a document");
        let target = desktop_target(Platform::Linux);
        let warnings = old.overwrite_warnings(&[SectionKind::General], &target);
        assert_eq!(warnings.len(), 1);
        save::loss(&warnings[0])
    };
    crate::i18n::init("en");
    let both = lost("[general]\noption_as_meta = true\nlink_click_modifier = \"super\"");
    assert_eq!(
        (both.section.as_str(), both.platform.as_str()),
        ("general", "macos")
    );
    assert_eq!(both.kinds, ["Use Option as Meta", "Link click modifier"]);
    assert_eq!(both.count, Some(2));
    let strange = lost("[general]\noption_as_meta = true\nstrange_words = 1");
    assert_eq!(strange.kinds, ["Use Option as Meta"]);
    assert_eq!(
        (strange.count, strange.more, both.more),
        (Some(2), true, false)
    );
    let unnamed = lost("[general]\nstrange_words = 1");
    assert_eq!((unnamed.count, unnamed.more), (Some(1), true));
    assert_eq!(unnamed.kinds, [""; 0]);
    // 경로를 다 싣지 못한 것도 센다.
    let text = document(
        "old",
        &section("general", "macos", "[general]\noption_as_meta = true"),
    );
    let old = Document::parse(&text).expect("a document");
    let target = desktop_target(Platform::Linux);
    let mut warnings = old.overwrite_warnings(&[SectionKind::General], &target);
    let values = warnings[0].lost.as_mut().expect("values");
    values[0].unlisted = 2;
    let cut = save::loss(&warnings[0]);
    assert_eq!((cut.count, cut.more), (Some(3), true));
    assert_eq!(cut.kinds, ["Use Option as Meta"]);
    let unknown = lost("[general]\noption_as_meta = 1");
    assert_eq!((unknown.count, unknown.kinds), (None, vec![]));
}

/// 질문의 행은 저장 화면의 섹션 목록과 같은 순서다. 문서의 순서나 견준 순서를 따르지 않는다.
#[test]
fn sections_in_the_question_are_in_the_order_of_the_screen() {
    use tasty_settings_share::desktop_target;
    use tasty_settings_share::doc::{Document, Platform, SectionKind};
    let kinds = [
        SectionKind::ChildGraph,
        SectionKind::Performance,
        SectionKind::Overlay,
        SectionKind::ModifierHint,
        SectionKind::General,
    ];
    let body: String = kinds
        .iter()
        .map(|kind| section(kind.name(), "macos", &format!("[{}]", kind.name())))
        .collect();
    let old = Document::parse(&document("old", &body)).expect("a document");
    let warnings = old.overwrite_warnings(&kinds, &desktop_target(Platform::Linux));
    let rows = save::losses(&warnings);
    let shown: Vec<&str> = rows.iter().map(|row| row.section.as_str()).collect();
    let on_screen: Vec<&str> = share_sections()
        .filter(|id| kinds.iter().any(|kind| kind.name() == *id))
        .collect();
    assert_eq!(shown.len(), kinds.len());
    assert_eq!(shown, on_screen);
}

/// 이유가 있는 실패와 없는 실패가 네 언어에서 모두 온전한 문장이다. 빈 이유가 앞에 빈칸을 남기지 않는다.
#[test]
fn failures_read_well_with_and_without_a_reason() {
    use tasty_ui_widgets::{HubNotSaved, HubReason, HubResult, HubResultSlot};
    let name = "failures_read_well_with_and_without_a_reason";
    if crate::test_support::rerun_alone(module_path!(), name) {
        return;
    }
    let mut page = signed_in();
    for (language, attempt) in [
        (
            "en",
            "This attempt changed nothing on Tasty Hub. Try again.",
        ),
        (
            "ko",
            "이번 시도에서는 Tasty Hub에서 아무것도 변경하지 않았습니다. 다시 시도하세요.",
        ),
        (
            "ja",
            "今回の操作では Tasty Hub 上で何も変更しませんでした。もう一度お試しください。",
        ),
        ("zh-Hans", "本次尝试未对 Tasty Hub 做任何更改。请重试。"),
    ] {
        tasty_i18n::preview_language(language);
        let busy = t("settings.hub.reason_busy");
        let cleared = |words| t_fmt("settings.hub.clear_failed", words);
        let not_saved = HubResultKind::NotSaved;
        for (kind, words) in [
            (not_saved(HubNotSaved::NotSent), attempt.to_owned()),
            (
                not_saved(HubNotSaved::Reason(HubReason::Busy)),
                busy.to_owned(),
            ),
            (
                HubResultKind::ClearNotSent { unsure: false },
                cleared(attempt),
            ),
            (HubResultKind::ClearUnsure(HubReason::Busy), cleared(busy)),
        ] {
            let mut state = page.rig.state().clone();
            state.results = vec![HubResult {
                id: 1,
                slot: Some(HubResultSlot { n: 1, name: None }),
                kind,
            }];
            page.show_state(&state);
            let texts = page.window.texts();
            assert!(texts.contains(&words), "{language} {words}: {texts:?}");
            assert!(!words.contains("  ") && !words.contains("{}"), "{words}");
        }
    }
}

/// 포커스가 없는 창에 그려진 알림은 본 것이 아니다. 그대로 창을 닫으면 페이지에 남는다.
#[test]
fn a_notice_in_a_window_without_the_focus_is_not_seen() {
    for focused in [false, true] {
        let mut page = signed_in();
        page.open_save();
        page.press(SEND);
        page.window.h.focused = focused;
        page.makes(Made::Nothing);
        assert!(page.shows("settings.hub.save_none"));
        page.turn();
        page.rig.service.window_closed();
        let left = page.rig.state().results.len();
        assert_eq!(left, usize::from(!focused), "{focused}");
    }
}

/// 다른 것이 덮은 화면에 그려진 알림도 본 것이 아니다.
#[test]
fn a_notice_on_a_covered_screen_is_not_seen() {
    let mut page = signed_in();
    page.open_save();
    page.press(SEND);
    page.makes(Made::Nothing);
    let hub = &mut page.window.st.hub;
    let theme = crate::theme::theme();
    for covered in [true, false] {
        hub.take_asks();
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            focused: true,
            ..egui::RawInput::default()
        };
        let mut out = ctx.run_ui(input, |ui| hub.draw(ui, &theme, covered));
        out.textures_delta.clear();
        assert_eq!(hub.take_asks().saw_save.is_some(), !covered, "{covered}");
    }
}

/// 받지 않은 저장은 하는 중으로 두지 않는다. 다른 화면의 저장은 시작하지 않는다.
#[test]
fn a_save_that_does_not_start_leaves_the_screen_usable() {
    let mut page = signed_in();
    page.open_save();
    page.press(SEND);
    page.window.wait();
    assert!(page.shows("settings.hub.saving"));
    let screen = page.save().number;
    page.window.st.hear_hub_save(screen, SaveNews::Idle);
    page.window.wait();
    assert!(page.saves() && !page.shows("settings.hub.saving"));

    let SlotsState::Loaded(listed) = page.rig.state().slots.clone() else {
        panic!("no list");
    };
    let hub = &mut page.window.st.hub;
    hub.take_asks();
    for (screen, starts) in [(screen + 1, false), (screen, true)] {
        let form = hub.save.as_ref().expect("a save screen").form.clone();
        hub.proceed_save(SaveAsk {
            screen,
            listed: listed.clone(),
            n: 1,
            form,
        });
        assert_eq!(hub.take_asks().save.is_some(), starts);
    }
}
