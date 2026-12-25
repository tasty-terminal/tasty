//! 저장 화면, 저장하는 행, 저장의 결과, 덮어쓰기 전의 질문.

use std::collections::BTreeSet;

use super::*;
use crate::share_sections;

const NAME: &str = "home";

fn form(selected: &[&str], mode: HubSaveMode) -> HubSaveForm {
    HubSaveForm {
        selected: selected.iter().map(|id| (*id).to_owned()).collect(),
        mode,
        name: NAME.to_owned(),
    }
}

fn ids(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| (*id).to_owned()).collect()
}

fn opened(slot: &HubSlot) -> HubSaveView<'_> {
    HubSaveView {
        slot,
        encrypted: false,
        step: HubSaveStep::Choose,
        notice: None,
        session: 1,
    }
}

/// 화면 하나와 거기서 고른 것.
struct Save {
    window: Window,
    form: std::cell::RefCell<HubSaveForm>,
}

type Drawn = (Option<HubSavePress>, Option<egui::Id>);

impl Save {
    fn new(form: HubSaveForm) -> Self {
        Self {
            window: Window::new(),
            form: form.into(),
        }
    }

    fn pass(&mut self, events: Vec<egui::Event>, view: &HubSaveView<'_>) -> Drawn {
        let form = &self.form;
        self.window.pass(events, &|ui, theme, _| {
            let pressed = hub_save(ui, theme, COPY, view, &mut form.borrow_mut());
            (pressed, ui.memory(|m| m.focused()))
        })
    }

    /// 화면이 자리를 잡을 때까지 그린다.
    fn show(&mut self, view: &HubSaveView<'_>) -> Drawn {
        self.pass(Vec::new(), view);
        self.pass(Vec::new(), view)
    }

    fn click(&mut self, label: &str, view: &HubSaveView<'_>) -> Option<HubSavePress> {
        let form = &self.form;
        self.window.press(label, 0, &|ui, theme, _| {
            hub_save(ui, theme, COPY, view, &mut form.borrow_mut())
        })
    }

    fn back(&mut self, view: &HubSaveView<'_>) -> Option<HubSavePress> {
        self.show(view);
        let title = self.window.rects("save_screen(1)")[0];
        let pos = title.left_center() - egui::vec2(16.0, 0.0);
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.pass(vec![egui::Event::PointerMoved(pos), button(true)], view);
        self.pass(vec![button(false)], view).0
    }

    fn key(&mut self, key: egui::Key, view: &HubSaveView<'_>) -> Drawn {
        let event = |pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        self.pass(vec![event(true), event(false)], view)
    }

    /// 포커스를 가진 것이 `label`을 담고 있다.
    fn focus_is_on(&self, focused: Option<egui::Id>, label: &str) -> bool {
        let Some(rect) = focused
            .and_then(|id| self.window.ctx.read_response(id))
            .map(|response| response.rect)
        else {
            return false;
        };
        rect.contains(self.window.rects(label)[0].center())
    }

    fn mode(&self) -> HubSaveMode {
        self.form.borrow().mode
    }
}

/// 암호로 잠긴 계정에서도 버튼은 있다. 호출자가 암호 입력부터 연다.
#[test]
fn a_slot_that_shows_no_contents_can_still_be_saved_to() {
    let slots = [slot(1, HubSlotState::Empty), slot(2, HubSlotState::Newer)];
    for sharing in [HubSharing::Off, HubSharing::On, HubSharing::Locked] {
        let mut window = Window::new();
        window.page(&view(signed_in(HubSlots::List(HubSlotList {
            slots: &slots,
            sharing,
            clearing: &[],
            saving: &[],
            getting: None,
        }))));
        let shown = window.words().iter().filter(|w| **w == "save_here").count();
        assert_eq!(shown, 2, "{sharing:?}");
        assert!(window.shows("empty"));
    }
}

/// 저장하는 칸이 있는 목록.
fn saving_list<'a>(slots: &'a [HubSlot], saving: &'a [(u8, ShareWait)]) -> HubPageView<'a> {
    view(signed_in(HubSlots::List(HubSlotList {
        slots,
        sharing: HubSharing::Off,
        clearing: &[],
        saving,
        getting: None,
    })))
}

/// 저장하는 행의 버튼은 바로 꺼지고, 여러 칸이 함께 그럴 수 있다. 그 칸의 내용은 본 것이 아니다.
#[test]
fn a_slot_being_saved_keeps_its_row_and_turns_its_buttons_off() {
    let slots = [
        slot(1, saved(Some("one"), None)),
        slot(2, HubSlotState::Empty),
        slot(3, saved(Some("three"), None)),
    ];
    let mut window = Window::new();
    assert_eq!(window.page(&saving_list(&slots, &[])).rows, [1, 2, 3]);
    let before = window.rects("one")[0];
    for wait in [HIDDEN, SHOWN] {
        let both = [(1, wait), (2, wait)];
        let view = saving_list(&slots, &both);
        assert_eq!(window.page(&view).rows, [3]);
        assert_eq!(window.rects("one")[0], before);
        assert!(window.shows("empty"));
        let words = window.words().iter().filter(|w| **w == "saving").count();
        assert_eq!(words, if wait.shown { 2 } else { 0 });
        let times = "saved_from(time1|macOS)";
        assert_eq!(window.shows(times), !wait.shown);
        for nth in [0, 1] {
            assert_eq!(window.click("save_here", nth, &view), None);
        }
        assert_eq!(window.click("clear", 0, &view), None);
        let third = window.click("save_here", 2, &view);
        assert_eq!(third, Some(HubAction::Save(3)));
    }
}

#[test]
fn the_screen_says_what_is_in_the_slot_and_what_can_be_done() {
    let form = || form(&["theme", "general"], HubSaveMode::Overwrite);
    let cases: [(HubSlotState, &[&str], &[&str]); 5] = [
        (
            HubSlotState::Empty,
            &["save_screen(1)", "plain_warn", "SLOT_NAME", "select_all"],
            &["IN_SLOT", "MODE", "RESULT"],
        ),
        (
            saved(Some("work"), Some("Desk")),
            &[
                "plain_warn",
                "IN_SLOT",
                "work",
                "saved_from(time1|macOS) \u{b7} Desk",
                "language, theme",
                "MODE",
                "mode_overwrite",
                "RESULT",
                "SLOT_NAME",
                "select_all",
            ],
            &["mode_newer", "mode_damaged"],
        ),
        (
            saved(None, None),
            &["IN_SLOT", "saved_from(time1|macOS)", "MODE"],
            &["untitled"],
        ),
        (
            HubSlotState::Newer,
            &[
                "IN_SLOT",
                "saved_at(time1)",
                "MODE",
                "mode_newer",
                "SLOT_NAME",
            ],
            &["RESULT", "mode_damaged"],
        ),
        (
            HubSlotState::Damaged,
            &[
                "IN_SLOT",
                "saved_at(time1)",
                "MODE",
                "mode_damaged",
                "SLOT_NAME",
            ],
            &["RESULT", "mode_newer"],
        ),
    ];
    for (state, words, absent) in cases {
        let slot = slot(1, state.clone());
        let mut save = Save::new(form());
        save.show(&opened(&slot));
        save.window.assert_order(words);
        for word in absent {
            assert!(!save.window.shows(word), "{state:?}: {word}");
        }
        save.show(&HubSaveView {
            encrypted: true,
            ..opened(&slot)
        });
        assert!(!save.window.shows("plain_warn"), "{state:?}");
    }
}

/// "저장 후"는 고른 섹션과 저장 방식에 따라 칸에 무엇이 남는지 말한다. 지워지는 것만 경고 색이다.
#[test]
fn the_lines_after_saving_follow_the_choice() {
    let slot = slot(1, saved(None, None));
    for (selected, mode, lines) in [
        (
            &["theme", "general"][..],
            HubSaveMode::Overwrite,
            &[
                ("result_overwritten", "theme"),
                ("result_added", "general"),
                ("result_kept", "language"),
            ][..],
        ),
        (
            &["theme", "general"],
            HubSaveMode::New,
            &[
                ("result_overwritten", "theme"),
                ("result_added", "general"),
                ("result_removed", "language"),
            ],
        ),
        (
            &["language", "theme"],
            HubSaveMode::New,
            &[("result_overwritten", "language, theme")],
        ),
    ] {
        let mut save = Save::new(form(selected, mode));
        save.show(&opened(&slot));
        for key in [
            "result_overwritten",
            "result_added",
            "result_kept",
            "result_removed",
        ] {
            let names = lines.iter().find(|(own, _)| *own == key);
            assert_eq!(save.window.shows(key), names.is_some(), "{key}");
            let Some((_, names)) = names else { continue };
            let label = save.window.rects(key)[0];
            let beside = |rect: &&Rect| rect.y_range().contains(label.center().y);
            let found = save.window.rects(names);
            assert!(found.iter().any(|rect| beside(&rect)), "{key}: {names}");
        }
        if lines.iter().any(|(key, _)| *key == "result_removed") {
            assert_eq!(
                save.window.ink("result_removed"),
                tone_ink(ShareTone::Warning)
            );
        }
    }
    let mut save = Save::new(form(&[], HubSaveMode::New));
    save.show(&opened(&slot));
    assert!(!save.window.shows("RESULT") && save.window.shows("MODE"));
}

#[test]
fn a_mode_is_chosen_by_mouse_or_arrow_keys() {
    let own = slot(1, saved(None, None));
    let view = opened(&own);
    let mut save = Save::new(form(&["theme"], HubSaveMode::Overwrite));
    save.click("mode_new_desc", &view);
    assert_eq!(save.mode(), HubSaveMode::New);
    save.click("mode_overwrite", &view);
    assert_eq!(save.mode(), HubSaveMode::Overwrite);

    // Tab은 고른 카드에만 멈추고, 방향키는 고른 것과 포커스를 함께 옮긴다.
    let mut focused = None;
    for _ in 0..8 {
        save.key(egui::Key::Tab, &view);
        focused = save.show(&view).1;
        if save.focus_is_on(focused, "mode_overwrite") {
            break;
        }
        assert!(!save.focus_is_on(focused, "mode_new"));
    }
    assert!(save.focus_is_on(focused, "mode_overwrite"));
    for (key, mode, label) in [
        (egui::Key::ArrowRight, HubSaveMode::New, "mode_new"),
        (
            egui::Key::ArrowDown,
            HubSaveMode::Overwrite,
            "mode_overwrite",
        ),
        (egui::Key::ArrowUp, HubSaveMode::New, "mode_new"),
        (
            egui::Key::ArrowLeft,
            HubSaveMode::Overwrite,
            "mode_overwrite",
        ),
    ] {
        save.key(key, &view);
        assert_eq!(save.mode(), mode, "{key:?}");
        let focused = save.show(&view).1;
        assert!(save.focus_is_on(focused, label), "{key:?}");
    }

    for (state, step) in [
        (HubSlotState::Newer, HubSaveStep::Choose),
        (HubSlotState::Damaged, HubSaveStep::Choose),
        (saved(None, None), HubSaveStep::Saving(HIDDEN)),
    ] {
        let slot = slot(1, state);
        let view = HubSaveView {
            step,
            ..opened(&slot)
        };
        let mut save = Save::new(form(&["theme"], HubSaveMode::New));
        save.click("mode_overwrite", &view);
        assert_eq!(save.mode(), HubSaveMode::New, "{step:?}");
    }
    // 읽을 수 없는 칸은 앞서 덮어쓰기를 골랐어도 비우고 저장한다.
    for state in [HubSlotState::Newer, HubSlotState::Damaged] {
        let mode = state.save_mode(HubSaveMode::Overwrite);
        assert_eq!(mode, HubSaveMode::New);
    }
}

#[test]
fn a_save_needs_a_section_and_a_short_name() {
    let slot = slot(1, HubSlotState::Empty);
    let view = opened(&slot);
    for (selected, name, long, ready) in [
        (&["theme"][..], "a".repeat(32), false, true),
        (&["theme"], "\u{ac00}".repeat(32), false, true),
        (&["theme"], "a".repeat(33), true, false),
        (&[], String::new(), false, false),
    ] {
        let mut save = Save::new(HubSaveForm {
            name: name.clone(),
            ..form(selected, HubSaveMode::Overwrite)
        });
        let pressed = save.click("save_action", &view);
        assert_eq!(pressed, ready.then_some(HubSavePress::Save), "{name}");
        assert_eq!(save.window.shows("name_too_long"), long);
        assert_eq!(save.back(&view), Some(HubSavePress::Back));
    }
}

/// 저장하는 동안에는 뒤로 가기도 고르기도 되지 않고, 앞의 알림은 사라진다.
#[test]
fn nothing_can_be_pressed_while_saving() {
    let slot = slot(1, saved(None, None));
    let notice = HubSaveNotice::Unsure(Some(HubReason::Busy));
    for wait in [HIDDEN, SHOWN] {
        let view = HubSaveView {
            step: HubSaveStep::Saving(wait),
            notice: Some(&notice),
            ..opened(&slot)
        };
        let mut save = Save::new(form(&["theme"], HubSaveMode::Overwrite));
        assert_eq!(save.click("save_action", &view), None);
        assert_eq!(save.back(&view), None);
        save.click("select_all", &view);
        assert_eq!(
            *save.form.borrow(),
            form(&["theme"], HubSaveMode::Overwrite)
        );
        assert_eq!(save.window.shows("saving"), wait.shown);
        assert!(!save.window.shows("save_failed") && !save.window.shows("refresh"));
    }
}

#[test]
fn a_notice_tells_how_the_save_ended() {
    use HubNotSaved as Not;
    use HubSaveNotice as Notice;
    let (danger, warning) = (ShareTone::Danger, ShareTone::Warning);
    let diff = HubSlotDiff {
        added: ids(&["bars"]),
        changed: ids(&["theme", "language"]),
        removed: Vec::new(),
    };
    let cases: [(Notice, ShareTone, &str, &[&str]); 14] = [
        (
            Notice::Unsure(Some(HubReason::Unreachable)),
            danger,
            "save_failed",
            &["save_failed_desc(reason_unreachable)"],
        ),
        (
            Notice::NotSaved(Not::Nothing),
            danger,
            "not_saved(1)",
            &["save_none"],
        ),
        (
            Notice::NotSaved(Not::NotMade(Some("denied".to_owned()))),
            danger,
            "not_saved(1)",
            &["save_not_made", "denied"],
        ),
        (
            Notice::NotSaved(Not::NotMade(None)),
            danger,
            "not_saved(1)",
            &["save_not_made"],
        ),
        (
            Notice::NotSaved(Not::Reason(HubReason::Busy)),
            danger,
            "not_saved(1)",
            &["reason_busy"],
        ),
        (
            Notice::NotSaved(Not::NotSent),
            danger,
            "not_saved(1)",
            &["op_failed_desc()"],
        ),
        (
            Notice::NotSaved(Not::NotAsked),
            danger,
            "not_saved(1)",
            &["save_not_asked"],
        ),
        (
            Notice::NotSaved(Not::NoKey),
            danger,
            "not_saved(1)",
            &["pw_locked_desc"],
        ),
        (
            Notice::NotSaved(Not::Check),
            danger,
            "not_saved(1)",
            &["save_check"],
        ),
        (Notice::Unsure(None), danger, "save_failed", &["save_check"]),
        (
            Notice::LeftOut(ids(&["theme", "general"])),
            warning,
            "list_updated",
            &["left_out_check(general, theme)"],
        ),
        (
            Notice::Conflict(diff),
            warning,
            "conflict(1)",
            &[
                "conflict_desc",
                "conflict_added(bars)",
                "conflict_changed(language, theme)",
            ],
        ),
        (
            Notice::Conflict(HubSlotDiff::default()),
            warning,
            "conflict(1)",
            &["conflict_desc"],
        ),
        (Notice::Emptied, warning, "emptied(1)", &["emptied_desc"]),
    ];
    let slot = slot(1, saved(None, None));
    for (notice, tone, title, body) in cases {
        let view = HubSaveView {
            notice: Some(&notice),
            ..opened(&slot)
        };
        let mut save = Save::new(form(&["theme"], HubSaveMode::Overwrite));
        save.show(&view);
        let words: Vec<&str> = [title]
            .into_iter()
            .chain(body.iter().copied())
            .chain(["plain_warn"])
            .collect();
        save.window.assert_order(&words);
        assert_eq!(save.window.ink(title), tone_ink(tone), "{title}");
        assert!(!save.window.shows("conflict_removed()"));
        let refresh = matches!(notice, Notice::Unsure(_));
        assert_eq!(save.window.shows("refresh"), refresh, "{title}");
        if refresh {
            let pressed = save.click("refresh", &view);
            assert_eq!(pressed, Some(HubSavePress::Refresh));
        }
    }
}

/// 칸에 남는 섹션이 있어서 넘었으면 그 말을 더하고, 최신 내용을 읽을 수 없으면 확인하라고 하지 않는다.
#[test]
fn a_notice_fits_what_is_in_the_slot() {
    let large = HubSaveNotice::TooLarge("4.6 MiB".to_owned());
    let own = saved(None, None);
    let some: &[&str] = &["theme"];
    let all: &[&str] = &["theme", "language"];
    for (state, selected, mode, kept) in [
        (own.clone(), some, HubSaveMode::Overwrite, true),
        (own.clone(), some, HubSaveMode::New, false),
        (own, all, HubSaveMode::Overwrite, false),
        (HubSlotState::Empty, some, HubSaveMode::Overwrite, false),
        (HubSlotState::Newer, some, HubSaveMode::Overwrite, false),
    ] {
        let slot = slot(1, state.clone());
        let mut save = Save::new(form(selected, mode));
        save.show(&HubSaveView {
            notice: Some(&large),
            ..opened(&slot)
        });
        let desc = "too_large_desc(4.6 MiB)";
        assert!(save.window.shows("too_large"));
        let with_kept = format!("{desc} too_large_kept");
        assert_eq!(save.window.shows(&with_kept), kept, "{state:?} {mode:?}");
        assert_eq!(save.window.shows(desc), !kept, "{state:?} {mode:?}");
    }
    let conflict = HubSaveNotice::Conflict(HubSlotDiff::default());
    for (state, body) in [
        (HubSlotState::Newer, "conflict_hidden"),
        (HubSlotState::Damaged, "conflict_hidden"),
        (saved(None, None), "conflict_desc"),
    ] {
        let slot = slot(1, state);
        let mut save = Save::new(form(some, HubSaveMode::Overwrite));
        save.show(&HubSaveView {
            notice: Some(&conflict),
            ..opened(&slot)
        });
        save.window.assert_order(&["conflict(1)", body, "MODE"]);
    }
    for (state, body) in [
        (HubSlotState::Newer, "conflict_hidden"),
        (HubSlotState::Damaged, "conflict_hidden"),
        (HubSlotState::Empty, "save_check"),
    ] {
        let slot = slot(1, state);
        for (notice, title) in [
            (HubSaveNotice::Unsure(None), "save_failed"),
            (HubSaveNotice::NotSaved(HubNotSaved::Check), "not_saved(1)"),
        ] {
            let mut save = Save::new(form(some, HubSaveMode::Overwrite));
            save.show(&HubSaveView {
                notice: Some(&notice),
                ..opened(&slot)
            });
            save.window.assert_order(&[title, body]);
        }
    }
}

/// 읽지 않은 내용이 있는 알림은 누른 방법과 상관없이 뒤로 가기가, 나머지는 키보드로 눌렀을 때 저장 버튼이 받는다.
/// 저장하는 동안에는 아무것도 받지 않고 끝난 뒤로 미룬다.
#[test]
fn the_end_of_a_save_decides_the_focus() {
    let own = slot(1, saved(None, None));
    let reread = [
        HubSaveNotice::Conflict(HubSlotDiff::default()),
        HubSaveNotice::Emptied,
        HubSaveNotice::LeftOut(ids(&["theme"])),
    ];
    let others = [
        HubSaveNotice::Unsure(Some(HubReason::Server)),
        HubSaveNotice::NotSaved(HubNotSaved::Nothing),
        HubSaveNotice::TooLarge(String::new()),
    ];
    let told = reread.iter().map(|notice| (notice, true));
    for (notice, back) in told.chain(others.iter().map(|notice| (notice, false))) {
        for keyboard in [true, false] {
            let mut save = Save::new(form(&["theme"], HubSaveMode::Overwrite));
            let saving = HubSaveView {
                step: HubSaveStep::Saving(HIDDEN),
                ..opened(&own)
            };
            save.show(&saving);
            remember_keyboard(&save.window.ctx, SharePage::Hub, keyboard);
            assert_eq!(save.show(&saving).1, None);
            let choose = HubSaveView {
                notice: Some(notice),
                ..opened(&own)
            };
            save.pass(
                Vec::new(),
                &HubSaveView {
                    step: HubSaveStep::Told,
                    ..choose
                },
            );
            let focused = save.show(&choose).1;
            let action = save.focus_is_on(focused, "save_action");
            assert_eq!(action, !back && keyboard, "{notice:?} {keyboard}");
            assert_eq!(focused.is_some(), back || keyboard, "{notice:?} {keyboard}");
            if back {
                let pressed = save.key(egui::Key::Enter, &choose).0;
                assert_eq!(pressed, Some(HubSavePress::Back), "{notice:?}");
            }
        }
    }
    // 질문이 덮은 동안에는 받지 않고, 취소하면 저장 버튼으로 돌아온다.
    let mut save = Save::new(form(&["theme"], HubSaveMode::Overwrite));
    save.show(&opened(&own));
    hub_popup_closed_by_key(&save.window.ctx);
    let covered = HubSaveView {
        step: HubSaveStep::Covered,
        ..opened(&own)
    };
    assert_eq!(save.show(&covered).1, None);
    let canceled = HubSaveView {
        step: HubSaveStep::Canceled,
        ..opened(&own)
    };
    save.pass(Vec::new(), &canceled);
    let focused = save.show(&opened(&own)).1;
    assert!(save.focus_is_on(focused, "save_action"));
}

/// 새 알림은 아래로 내려 두었던 화면에서도 보인다.
#[test]
fn a_new_notice_brings_the_screen_to_its_top() {
    let slot = slot(1, saved(None, None));
    let notice = HubSaveNotice::Unsure(Some(HubReason::Server));
    let mut save = Save::new(form(&["theme"], HubSaveMode::Overwrite));
    save.window.size.y = 400.0;
    save.show(&opened(&slot));
    let top = save.window.rects("plain_warn")[0].top();
    let center = save.window.rects("MODE")[0].center();
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -300.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: egui::Modifiers::NONE,
    };
    save.pass(
        vec![egui::Event::PointerMoved(center), wheel],
        &opened(&slot),
    );
    for _ in 0..40 {
        save.pass(Vec::new(), &opened(&slot));
    }
    let shown = save
        .window
        .texts
        .iter()
        .find(|(word, _)| word == "plain_warn");
    assert!(shown.is_none_or(|(_, rect)| rect.top() < top - 100.0));
    let told = HubSaveView {
        notice: Some(&notice),
        ..opened(&slot)
    };
    save.pass(
        Vec::new(),
        &HubSaveView {
            step: HubSaveStep::Told,
            ..told
        },
    );
    for _ in 0..40 {
        save.pass(Vec::new(), &told);
    }
    let title = save.window.rects("save_failed")[0].top();
    assert!((title - top).abs() < 16.0, "{title} {top}");
}

/// 저장의 결과. 제목은 그때 일어난 일이고, 본문은 그 칸의 지금 모양을 따른다.
#[test]
fn a_save_result_says_what_can_be_done_with_the_row_there_is() {
    use HubNotSaved as Not;
    use HubResultKind as Kind;
    let (danger, warning) = (ShareTone::Danger, ShareTone::Warning);
    // 열림, 비어 있음, 잠김, 새 형식, 손상, 이전 상태, 저장하는 중, 목록 없음.
    let contents = [
        "conflict_desc",
        "conflict_desc",
        "locked_desc",
        "conflict_hidden",
        "conflict_hidden",
        "conflict_unread",
        "conflict_unread",
        "conflict_unread",
    ];
    let check = [
        "save_check",
        "save_check",
        "locked_desc",
        "conflict_hidden",
        "conflict_hidden",
        "save_check_unread",
        "save_check_unread",
        "save_check_unread",
    ];
    let line = "slot(1) \u{b7} one";
    let cases: [(Kind, ShareTone, &str, bool, [&str; 8]); 9] = [
        (
            Kind::SaveMoved(HubSaveMoved::Changed),
            warning,
            "conflict(1)",
            false,
            contents,
        ),
        (
            Kind::SaveMoved(HubSaveMoved::Emptied),
            warning,
            "emptied(1)",
            false,
            contents,
        ),
        (
            Kind::SaveMoved(HubSaveMoved::Keys),
            warning,
            "op_conflict",
            true,
            check,
        ),
        (Kind::SaveUnsure(None), danger, "save_failed", true, check),
        (
            Kind::NotSaved(Not::Check),
            danger,
            "not_saved(1)",
            false,
            check,
        ),
        (
            Kind::NotSaved(Not::NoKey),
            danger,
            "not_saved(1)",
            false,
            check,
        ),
        (
            Kind::SaveUnsure(Some(HubReason::Server)),
            danger,
            "save_failed",
            true,
            ["save_failed_desc(reason_server)"; 8],
        ),
        (
            Kind::NotSaved(Not::NotAsked),
            danger,
            "not_saved(1)",
            false,
            ["save_not_asked"; 8],
        ),
        (
            Kind::TooLarge("4.6 MiB".to_owned()),
            danger,
            "too_large",
            true,
            ["too_large_desc(4.6 MiB)"; 8],
        ),
    ];
    let shapes = [
        saved(None, None),
        HubSlotState::Empty,
        HubSlotState::Locked,
        HubSlotState::Newer,
        HubSlotState::Damaged,
        HubSlotState::Older,
    ];
    for (kind, tone, title, named, bodies) in cases {
        let results = [HubResult {
            id: 7,
            slot: Some(HubResultSlot {
                n: 1,
                name: Some("one".to_owned()),
            }),
            kind: kind.clone(),
        }];
        for (at, body) in bodies.into_iter().enumerate() {
            let rows = [slot(
                1,
                shapes.get(at).cloned().unwrap_or(saved(None, None)),
            )];
            let waiting = [(1, HIDDEN)];
            let slots = match at {
                7 => HubSlots::Failed(HubReason::Busy),
                _ => HubSlots::List(HubSlotList {
                    slots: &rows,
                    sharing: HubSharing::On,
                    clearing: &[],
                    saving: if at == 6 { &waiting } else { &[] },
                    getting: None,
                }),
            };
            let view = HubPageView {
                results: &results,
                ..view(signed_in(slots))
            };
            let mut window = Window::new();
            let drawn = window.page(&view);
            assert_eq!(drawn.shown, [HubNoticeId::Result(7)]);
            window.assert_order(&[title, body, "unsure_close"]);
            assert_eq!(window.ink(title), tone_ink(tone), "{title}");
            assert_eq!(window.shows(line), named, "{title}");
        }
    }
}

/// 키가 없어 저장하지 못했다는 말은 암호를 넣을 때까지다.
#[test]
fn a_missing_key_is_told_until_the_passphrase_is_entered() {
    let results = [HubResult {
        id: 1,
        slot: Some(HubResultSlot { n: 1, name: None }),
        kind: HubResultKind::NotSaved(HubNotSaved::NoKey),
    }];
    for (state, sharing, body) in [
        (HubSlotState::Locked, HubSharing::Locked, "pw_locked_desc"),
        (HubSlotState::Empty, HubSharing::Locked, "pw_locked_desc"),
        (saved(None, None), HubSharing::On, "save_check"),
    ] {
        let rows = [slot(1, state)];
        let mut window = Window::new();
        window.page(&HubPageView {
            results: &results,
            ..view(signed_in(HubSlots::List(HubSlotList {
                slots: &rows,
                sharing,
                clearing: &[],
                saving: &[],
                getting: None,
            })))
        });
        window.assert_order(&["not_saved(1)", body, "unsure_close"]);
    }
}

#[test]
fn a_save_that_changed_something_says_what() {
    let (some, none) = (ids(&["theme", "general"]), Vec::new());
    for (left_out, kept, repaired, title, body) in [
        (
            &some,
            false,
            &none,
            "left_out(1)",
            &["left_out_desc(general, theme)"][..],
        ),
        (
            &some,
            true,
            &none,
            "left_out(1)",
            &["left_out_desc(general, theme) left_out_kept"],
        ),
        (
            &some,
            false,
            &some,
            "left_out(1)",
            &[
                "left_out_desc(general, theme)",
                "repaired_desc(general, theme)",
            ],
        ),
        (
            &none,
            false,
            &some,
            "repaired(1)",
            &["repaired_desc(general, theme)"],
        ),
    ] {
        let results = [HubResult {
            id: 1,
            slot: Some(HubResultSlot {
                n: 1,
                name: Some("one".to_owned()),
            }),
            kind: HubResultKind::Saved {
                left_out: left_out.clone(),
                kept,
                repaired: repaired.clone(),
            },
        }];
        let mut window = Window::new();
        window.page(&HubPageView {
            results: &results,
            ..view(signed_in(HubSlots::Loading))
        });
        let words: Vec<&str> = [title].into_iter().chain(body.iter().copied()).collect();
        window.assert_order(&words);
        assert!(!window.shows("slot(1) \u{b7} one"));
        let theme = tasty_themes::mocha_fallback();
        let info = theme.accent_info_raised().to_egui();
        let warn = tone_ink(ShareTone::Warning);
        let ink = if left_out.is_empty() { info } else { warn };
        assert_eq!(window.ink(title), ink);
    }
}

/// 사라지는지 알 수 없는 것은 사라진다고 하지 않지만, 확인 버튼은 위험한 쪽이다. 처음 포커스는 늘 취소다.
#[test]
fn the_question_about_another_platform_counts_what_is_lost() {
    let row = |section: &str, count, kinds: &[&str]| HubLoss {
        section: section.to_owned(),
        platform: "macos".to_owned(),
        count,
        kinds: ids(kinds),
        more: false,
    };
    let more = |row: HubLoss| HubLoss { more: true, ..row };
    let some = more(row("general", Some(3), &["A"]));
    let unnamed = more(row("keybindings", Some(2), &[]));
    let two = row("general", Some(2), &["A", "B"]);
    let one = row("keybindings", Some(1), &["C"]);
    let none = row("theme", Some(0), &[]);
    let unknown = row("bars", None, &[]);
    let lines: &[&str] = &["loss_row(2|A, B)", "loss_row(1|C)"];
    for (rows, title, body, confirm, lines) in [
        (
            vec![two.clone(), one],
            "loss_title",
            "loss_body",
            "loss_confirm",
            lines,
        ),
        (
            vec![none.clone()],
            "loss_title_none",
            "loss_body_none",
            "save_action",
            &["loss_row_none"],
        ),
        (
            vec![none.clone(), unknown.clone()],
            "loss_title_none",
            "loss_body_none",
            "loss_confirm",
            &["loss_row_none", "loss_row_unknown"],
        ),
        (
            vec![two, unknown, none],
            "loss_title",
            "loss_body",
            "loss_confirm",
            &["loss_row(2|A, B)", "loss_row_unknown", "loss_row_none"],
        ),
        (
            vec![some, unnamed.clone()],
            "loss_title",
            "loss_body",
            "loss_confirm",
            &["loss_row_more(3|A)", "loss_row_unnamed(2)"],
        ),
        (
            vec![unnamed],
            "loss_title",
            "loss_body",
            "loss_confirm",
            &["loss_row_unnamed(2)"],
        ),
    ] {
        let mut window = Window::new();
        window.size.x = 440.0;
        let draw = |ui: &mut egui::Ui, theme: &Theme, _: &mut String| {
            let pressed = hub_popup(ui, theme, COPY, HubPopup::Loss(&rows), true);
            (pressed, ui.memory(|m| m.focused()))
        };
        window.pass(Vec::new(), &draw);
        let focused = window.pass(Vec::new(), &draw).1.expect("a focused button");
        let rect = window.ctx.read_response(focused).expect("a button").rect;
        assert!(rect.contains(window.rects("cancel")[0].center()));
        window.assert_order(&[title, body, "loss_source(macOS)", confirm]);
        window.assert_order(lines);
        for row in &rows {
            assert!(window.shows(&row.section), "{}", row.section);
        }
        let pressed = window.press(confirm, 0, &draw).0;
        assert_eq!(pressed, Some(HubPopupPress::Confirm));
        let pressed = window.press("cancel", 0, &draw).0;
        assert_eq!(pressed, Some(HubPopupPress::Cancel));
    }
}

/// 내용을 보일 수 없는 칸은 저장한 시각만 말한다. 처음 포커스는 취소다.
#[test]
fn the_question_about_a_hidden_slot_says_when_it_was_saved() {
    let hidden = slot(3, HubSlotState::Newer);
    let draw = |ui: &mut egui::Ui, theme: &Theme, _: &mut String| {
        let pressed = hub_popup(ui, theme, COPY, HubPopup::Replace(&hidden), true);
        (pressed, ui.memory(|m| m.focused()))
    };
    let mut window = Window::new();
    window.pass(Vec::new(), &draw);
    let focused = window.pass(Vec::new(), &draw).1.expect("a focused button");
    let rect = window.ctx.read_response(focused).expect("a button").rect;
    assert!(rect.contains(window.rects("cancel")[0].center()));
    let line = hidden.saved_line(COPY).expect("a time");
    window.assert_order(&["replace_title(3)", "replace_body", &line, "loss_confirm"]);
    let pressed = window.press("loss_confirm", 0, &draw).0;
    assert_eq!(pressed, Some(HubPopupPress::Confirm));
}

/// 행이 많아도 제목과 버튼은 그 자리에 있고, 사이는 버튼에 포커스를 둔 채 키로 움직인다.
#[test]
fn many_rows_scroll_between_the_title_and_the_buttons() {
    let rows: Vec<HubLoss> = share_sections()
        .map(|id| HubLoss {
            section: id.to_owned(),
            platform: "macos".to_owned(),
            count: Some(0),
            kinds: Vec::new(),
            more: false,
        })
        .collect();
    let first = std::cell::Cell::new(true);
    let draw = |ui: &mut egui::Ui, theme: &Theme, _: &mut String| {
        hub_popup(ui, theme, COPY, HubPopup::Loss(&rows), first.replace(false));
        ui.memory(|m| m.focused())
    };
    let mut window = Window::new();
    window.size = egui::vec2(440.0, 400.0);
    window.pass(Vec::new(), &draw);
    let focused = window.pass(Vec::new(), &draw);
    let tops = |window: &Window| {
        ["loss_title_none", "cancel", "loss_body_none"].map(|label| window.rects(label)[0].top())
    };
    let start = tops(&window);
    assert!(start[0] < start[2] && start[2] < start[1]);
    assert!(window.rects("cancel")[0].bottom() < window.size.y);
    let mut key = |key| {
        let event = |pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        window.pass(vec![event(true)], &draw);
        assert_eq!(window.pass(vec![event(false)], &draw), focused, "{key:?}");
        let now = tops(&window);
        assert_eq!(now[..2], start[..2], "{key:?}");
        start[2] - now[2]
    };
    let line = key(egui::Key::ArrowDown);
    assert!(line > 0.0);
    let page = key(egui::Key::PageDown) - line;
    // 글의 자리는 화소에 맞춰진다. 한 줄에서 0.5까지 어긋난 것이 아홉 배가 된다.
    assert!((page - 9.0 * line).abs() <= 5.0, "{page} {line}");
    assert!((key(egui::Key::ArrowUp) - page).abs() < 2.0);
    for _ in 0..3 {
        key(egui::Key::PageUp);
    }
    assert!(key(egui::Key::ArrowUp).abs() < 1.0);
}

#[test]
fn a_typed_name_stays_out_of_debug() {
    let form = HubSaveForm {
        name: "NAME-SAVE-20".to_owned(),
        ..HubSaveForm::default()
    };
    let shown = format!("{form:?}");
    assert!(
        shown.contains("Overwrite") && shown.contains(".."),
        "{shown}"
    );
    assert!(!shown.contains("NAME-SAVE-20"), "{shown}");
    assert_eq!(form.selected, BTreeSet::new());
}
