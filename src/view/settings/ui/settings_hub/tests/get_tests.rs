//! 저장 칸을 받아 가져온다. 가져오기 작업은 시험이 준 결과로 대신한다.

use serde_json::json;

use super::super::super::settings_share::tests::{import_failure, report};
use super::*;
use crate::app::hub_account::SlotsState;
use crate::app::settings::settings_import::OUTCOME_UNKNOWN;
use crate::app::settings::settings_share::{ImportFrom, ShareRequest, ShareResult};
use crate::i18n::{t_args, t_count, t_fmt};

pub(super) const GET: &str = "GET /api/v1/me/settings/slots/1";

impl Page {
    /// 첫 칸을 받고, 미리보기를 만들어 달라는 부탁의 번호를 준다.
    fn read(&mut self) -> u64 {
        self.press("settings.hub.get");
        self.until("the slot", |state| state.getting.is_none());
        let [ShareRequest::Read { ticket, from }] = &self.window.requests()[..] else {
            panic!("one read");
        };
        assert!(matches!(from, ImportFrom::Slot(_)));
        *ticket
    }

    /// 가져오기 화면을 연다.
    fn open_slot(&mut self) {
        let ticket = self.read();
        self.window
            .finish(ticket, ShareResult::Imported(Ok(report())));
        assert!(self.opened());
    }

    /// 고른 섹션을 가져오기 시작하고 부탁의 번호를 준다.
    fn import(&mut self) -> u64 {
        self.press("settings.share.import_action");
        self.window.ticket()
    }

    /// 가져오기의 결과를 주고, 페이지에 남길 것을 서비스에 준다.
    fn imported(&mut self, ticket: u64, result: ShareResult) {
        self.window.finish(ticket, result);
        self.turn();
        self.toasts.extend(self.window.toasts());
    }

    fn back(&mut self) {
        let title = t_fmt("settings.hub.get_screen", "1");
        self.window.press_back(&title);
        self.turn();
    }

    fn opened(&mut self) -> bool {
        let title = t_fmt("settings.hub.get_screen", "1");
        self.window.texts().contains(&title)
    }
}

/// 받는 동안 그 줄의 버튼은 바로 꺼지고 문구는 잠시 뒤에 나온다. 미리보기까지 만들어야 화면이 바뀐다.
#[test]
fn a_slot_is_opened_and_imported() {
    let mut page = signed_in();
    let reads = page.rig.hub.count(GET);
    let (held, release) = page.rig.hub.hold(GET);
    page.press("settings.hub.get");
    held.recv_timeout(std::time::Duration::from_secs(20))
        .expect("the request");
    page.press("settings.hub.get");
    assert_eq!(page.rig.hub.count(GET), reads + 1);
    assert!(!page.shows("settings.hub.getting"), "not at once");
    page.window.wait();
    assert!(page.shows("settings.hub.getting"));
    drop(release);
    page.until("the slot", |state| state.getting.is_none());
    let ticket = page.window.ticket();
    assert!(page.shows("settings.hub.getting") && !page.opened());
    page.window
        .finish(ticket, ShareResult::Imported(Ok(report())));
    assert!(page.opened() && page.says("work"));

    page.back();
    assert!(!page.opened() && page.shows("settings.hub.get"));
    page.open_slot();
    let ticket = page.import();
    page.back();
    assert!(page.opened(), "it is being applied");
    page.imported(ticket, ShareResult::Imported(Ok(report())));
    assert!(!page.opened());
    let told = t_count("settings.share.imported_restart", 2, &["2"]);
    assert_eq!(page.toasts, [(told, ToastKind::Success)]);
    assert!(page.rig.state().results.is_empty());
}

/// 칸에 없어 기본값으로 돌아가는 값과 기본 단축키를 얻지 못하는 동작을 파일에서 가져올 때처럼 말한다.
#[test]
fn a_slot_tells_what_it_does_not_have() {
    let mut page = signed_in();
    let ticket = page.read();
    let mut preview = report();
    preview["sections"][1]["changes"] = json!(5);
    preview["sections"][1]["reset"] = json!(3);
    preview["sections"][1]["default_taken"] = json!(2);
    page.window
        .finish(ticket, ShareResult::Imported(Ok(preview)));
    assert!(page.opened());
    for (key, n) in [
        ("settings.share.changes", 5),
        ("settings.share.reset", 3),
        ("settings.share.default_taken", 2),
    ] {
        let line = t_count(key, n, &[&n.to_string()]);
        assert!(page.says(&line), "{line}");
    }
}

/// 저장하지 않은 편집은 받기 전에도, 가져오기 전에도 먼저 묻는다. 문구는 저장 칸의 것이다.
#[test]
fn unsaved_edits_are_settled_before_a_slot_is_read_or_imported() {
    let mut page = signed_in();
    let reads = page.rig.hub.count(GET);
    page.window.edit();
    page.press("settings.hub.get");
    assert!(page.window.asks() && page.shows("settings.hub.unsaved_body"));
    page.press("settings.share.cancel");
    assert_eq!(page.rig.hub.count(GET), reads);
    page.press("settings.hub.get");
    page.press("settings.share.unsaved_discard");
    page.until("the slot", |state| state.getting.is_none());
    assert!(!page.window.edited());
    let ticket = page.window.ticket();
    page.window
        .finish(ticket, ShareResult::Imported(Ok(report())));

    page.window.edit();
    page.press("settings.share.import_action");
    assert!(page.window.asks() && page.shows("settings.hub.unsaved_body"));
    assert!(page.window.requests().is_empty());
    page.press("settings.share.unsaved_discard");
    page.window.ticket();
}

/// 목록을 만들지 못하면 화면을 열지 않고 저장 칸 위에서 알린다.
#[test]
fn a_slot_that_could_not_be_listed_is_told_over_the_slots() {
    let mut page = signed_in();
    let ticket = page.read();
    page.imported(ticket, import_failure(json!({ "reason": "not_ready" })));
    assert!(!page.opened() && page.shows("settings.share.import_failed"));
    assert!(page.shows("settings.share.import_not_started") && page.says("work"));
    assert_eq!(page.toasts, []);
}

/// 실패는 그 화면에서 다시 할 수 있다. 이 컴퓨터의 설정이 달라졌으면 새 목록을 보인다.
#[test]
fn a_failed_import_of_a_slot_can_be_tried_again() {
    let mut page = signed_in();
    page.open_slot();
    let ticket = page.import();
    let details = json!({ "reason": "not_saved", "file": "plugins.toml" });
    page.imported(ticket, import_failure(details));
    let words = t_args("settings.share.import_failed_desc", &["plugins.toml"]);
    assert!(page.opened() && page.says(&words));
    let ticket = page.import();
    let mut changed = report();
    changed["reason"] = json!("preview_changed");
    changed["changed_sections"] = json!(["overlay"]);
    page.imported(ticket, import_failure(changed));
    assert!(page.opened() && !page.says(&words));
    page.import();
    assert!(page.toasts.is_empty() && page.rig.state().results.is_empty());
}

/// 화면이 보이지 않을 때 끝난 실패는 화면을 닫고 알림으로 남는다.
#[test]
fn a_failed_import_ends_as_a_notice_on_another_page() {
    let mut page = signed_in();
    page.open_slot();
    let ticket = page.import();
    page.window.show_page(false);
    page.imported(
        ticket,
        import_failure(json!({ "reason": "preview_changed" })),
    );
    assert_eq!(page.toasts.len(), 1);
    assert_eq!(page.toasts[0].1, ToastKind::Error);
    page.window.show_page(true);
    assert!(!page.opened() && page.shows("settings.share.import_failed"));
    assert!(page.shows("settings.hub.import_changed"));
    assert!(!page.shows("settings.share.import_changed"));
}

/// 끝났는지 모르는 가져오기의 경고는 가져오기 / 내보내기에만 있다. 보고 있었으면 그 페이지로 가고, 아니면 토스트가 볼
/// 곳을 말한다.
#[test]
fn an_unsure_import_of_a_slot_is_told_on_the_page_of_imports() {
    for here in [true, false] {
        let mut page = signed_in();
        page.open_slot();
        let ticket = page.import();
        page.window.show_page(here);
        page.imported(
            ticket,
            import_failure(json!({ "reason": OUTCOME_UNKNOWN, "outcome": "unknown" })),
        );
        assert_eq!(page.toasts.len(), usize::from(!here));
        assert!(page.rig.state().results.is_empty());
        page.window.show_page(true);
        if !here {
            assert!(!page.opened() && !page.shows("settings.share.import_unsure"));
            page.window.st.general_sub_tab = GeneralSubTab::ImportExport;
        }
        assert!(page.shows("settings.share.import_unsure"));
    }
}

/// 미리보기를 보다 로그아웃하면 받은 것을 버린다. 이미 맡긴 가져오기는 끝까지 알리지만 칸 이름은 없다.
#[test]
fn signing_out_drops_the_preview_but_not_the_import() {
    for started in [false, true] {
        let mut page = signed_in();
        page.open_slot();
        let ticket = started.then(|| page.import());
        page.window.st.hub.asks.sign_out = true;
        page.turn();
        page.until("the sign out", |state| {
            matches!(state.login, LoginState::SignedOut { .. })
        });
        assert_eq!(page.opened(), started);
        let Some(ticket) = ticket else {
            assert!(page.window.st.hub.get.is_none() && page.shows("settings.hub.sign_in"));
            continue;
        };
        let details = json!({ "reason": "not_saved", "file": "plugins.toml" });
        page.imported(ticket, import_failure(details));
        assert!(!page.opened() && page.shows("settings.hub.sign_in"));
        assert!(page.shows("settings.share.import_failed") && !page.says("work"));
        assert_eq!(page.rig.state().results[0].slot, None);
    }
}

/// 미리보기를 만드는 동안 저장 화면을 열면 받은 문서를 버린다.
#[test]
fn opening_the_save_screen_drops_a_slot_that_is_not_open_yet() {
    let mut page = signed_in();
    page.read();
    assert!(page.window.st.hub.get.is_some());
    page.window.st.hub.open_save(1);
    assert!(page.window.st.hub.save.is_some());
    assert!(page.window.st.hub.get.is_none());
}

/// 받는 동안 다른 페이지로 가면 온 문서를 열지 않는다. 미리보기를 만드는 동안이어도 같다.
#[test]
fn leaving_the_page_drops_the_slot_that_is_not_open_yet() {
    let mut page = signed_in();
    let (held, release) = page.rig.hub.hold(GET);
    page.press("settings.hub.get");
    held.recv_timeout(std::time::Duration::from_secs(20))
        .expect("the request");
    page.window.show_page(false);
    page.turn();
    assert_eq!(page.rig.state().getting, None);
    drop(release);
    page.window.show_page(true);
    page.window.st.hub.asks.refresh = true;
    page.turn();
    page.settled();
    assert!(page.window.requests().is_empty() && page.window.st.hub.get.is_none());

    let ticket = page.read();
    page.window.show_page(false);
    page.window
        .finish(ticket, ShareResult::Imported(Ok(report())));
    page.window.show_page(true);
    assert!(!page.opened() && page.shows("settings.hub.get"));
}

/// 받으려던 칸이 바뀌어 목록이 바로 새것이 되면, 앞 목록을 보고 연 질문은 닫힌다.
#[test]
fn a_question_is_withdrawn_when_getting_a_slot_brings_a_new_list() {
    let mut page = signed_in();
    let newer = document("newer", "");
    page.rig.hub.stored(|stored| stored.other_saves(0, &newer));
    let (held, release) = page.rig.hub.hold(GET);
    page.press("settings.hub.get");
    held.recv_timeout(std::time::Duration::from_secs(20))
        .expect("the request");
    let (listed, slot) = page.window.st.hub.slot(1).expect("the slot");
    page.window.st.hub.ask(Question::Clear(listed, slot));
    page.window.draw();
    assert!(page.asks());
    drop(release);
    page.until("the slot", |state| state.getting.is_none());
    assert!(matches!(page.rig.state().slots, SlotsState::Loaded(_)));
    assert!(!page.asks() && page.says("newer"));
}

/// 화면이 든 이름과 설정값은 로그에 남길 수 있는 글에 나오지 않는다.
#[test]
fn the_preview_stays_out_of_debug() {
    let mut shown = report();
    shown["sections"][0]["changed"] = json!(["VALUE-PREVIEW-23"]);
    let mut page = signed_in();
    let ticket = page.read();
    page.window
        .finish(ticket, ShareResult::Imported(Ok(shown.clone())));
    let Some(Get::Open { document, pane }) = &page.window.st.hub.get else {
        panic!("a preview");
    };
    assert_eq!(document.origin.slot.name.as_deref(), Some("work"));
    let text = format!("{document:?} {pane:?}");
    assert!(text.contains("SlotDocument") && text.contains("language"));
    assert!(
        !text.contains("VALUE-PREVIEW-23") && !text.contains("work"),
        "{text}"
    );
    page.press("settings.share.import_action");
    let requests = page.window.requests();
    let [ShareRequest::Import { preview, .. }] = &requests[..] else {
        panic!("one import");
    };
    assert_eq!(*preview, shown);
    let results = [
        ShareResult::Imported(Ok(shown.clone())),
        import_failure(shown),
    ];
    let text = format!("{requests:?} {results:?}");
    assert!(text.contains("import") && text.contains("Imported"));
    assert!(
        !text.contains("VALUE-PREVIEW-23") && !text.contains("work"),
        "{text}"
    );
}

/// 다른 페이지로 가면 가져오기를 맡기지 않은 미리보기를 버린다. 편집을 물으려던 것도 거둔다. 맡긴 것은 끝까지 한다.
#[test]
fn leaving_the_page_drops_a_preview_that_is_not_being_applied() {
    for started in [false, true] {
        let mut page = signed_in();
        page.open_slot();
        let ticket = started.then(|| page.import());
        page.window.show_page(false);
        page.turn();
        page.window.show_page(true);
        assert_eq!(page.opened(), started);
        let Some(ticket) = ticket else {
            assert!(page.window.st.hub.get.is_none() && page.shows("settings.hub.get"));
            continue;
        };
        page.imported(ticket, ShareResult::Imported(Ok(report())));
        assert!(!page.opened() && page.toasts.len() == 1);
    }
    let mut page = signed_in();
    page.open_slot();
    page.window.edit();
    page.press("settings.share.import_action");
    assert!(page.window.asks());
    page.window.show_page(false);
    page.turn();
    assert!(!page.window.asks() && page.window.edited());
    page.window.show_page(true);
    assert!(!page.opened() && !page.window.asks());
}

/// 로그아웃이 데이터 키만 지우고 멈추면 로그인은 남지만, 열린 미리보기와 만드는 중인 미리보기는 버린다.
#[test]
fn a_sign_out_that_stopped_drops_the_preview_but_not_the_import() {
    for stage in ["listing", "open", "importing"] {
        let mut page = signed_in();
        let ticket = match stage {
            "listing" => page.read(),
            _ => {
                page.open_slot();
                0
            }
        };
        let ticket = match stage {
            "importing" => page.import(),
            _ => ticket,
        };
        page.rig.stop_the_sign_out();
        page.show();
        assert_eq!(page.opened(), stage == "importing", "{stage}");
        assert_eq!(page.window.st.hub.get.is_some(), stage == "importing");
        match stage {
            "listing" => {
                page.window
                    .finish(ticket, ShareResult::Imported(Ok(report())));
                assert!(!page.opened());
            }
            "importing" => {
                let details = json!({ "reason": "not_saved", "file": "plugins.toml" });
                page.imported(ticket, import_failure(details));
                // 이 화면에서 다시 하게 두지 않는다. 같은 로그인의 칸이라 이름은 말한다.
                assert!(!page.opened() && page.shows("settings.share.import_failed"));
                assert!(page.rig.state().results[0].slot.is_some());
            }
            _ => {}
        }
    }
}

/// 가져오기 화면이 저장 칸을 덮은 동안 끝난 비우기는 다른 페이지에 있을 때처럼 토스트로도 알린다.
#[test]
fn a_clear_that_ends_behind_the_preview_is_told_in_a_toast() {
    for (covered, conflict) in [(true, false), (true, true), (false, false), (false, true)] {
        let mut page = signed_in();
        let other = document("other", "");
        page.rig.hub.stored(|stored| stored.other_saves(1, &other));
        page.press("settings.hub.refresh");
        page.settled();
        if conflict {
            page.rig.hub.stored(|stored| stored.other_saves(0, &other));
        } else {
            page.rig.hub.refuse(CLEAR, 429, "{}");
        }
        let (held, release) = page.rig.hub.hold(CLEAR);
        let (listed, _) = page.window.st.hub.slot(1).expect("the slot");
        if covered {
            // 버튼의 글이 같으면 아래 줄의 것을 누른다.
            let ticket = page.read();
            page.window
                .finish(ticket, ShareResult::Imported(Ok(report())));
        }
        page.window.st.hub.asks.clear = Some((listed, 1));
        page.turn();
        held.recv_timeout(std::time::Duration::from_secs(20))
            .expect("the request");
        drop(release);
        page.until("the clear", |state| state.clearing.is_empty());
        assert_eq!(page.window.st.hub.has_preview(), covered);
        assert_eq!(page.toasts.len(), usize::from(covered), "{conflict}");
        let title = match conflict {
            true => "settings.hub.op_conflict",
            false => "settings.hub.clear_failed",
        };
        let start = crate::i18n::t(title)
            .split("{")
            .next()
            .expect("words")
            .to_owned();
        assert!(
            page.toasts
                .iter()
                .all(|(words, _)| words.contains(start.trim()))
        );
    }
}
