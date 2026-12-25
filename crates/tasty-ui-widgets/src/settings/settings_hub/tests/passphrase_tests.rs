//! 공유 암호의 영역과 팝업, 새 복구 키의 팝업.

use super::*;
use crate::settings::settings_share::parts::take_keyboard;

use HubPassphraseKind::{Change, Enter, NewKey, TurnOff, TurnOn};

const LONG: &str = "ten chars!";

fn shared(slots: &[HubSlot], sharing: HubSharing) -> HubSlots<'_> {
    HubSlots::List(HubSlotList {
        slots,
        sharing,
        clearing: &[],
        saving: &[],
        getting: None,
    })
}

fn ask(kind: HubPassphraseKind) -> HubPassphraseView<'static> {
    HubPassphraseView {
        kind,
        step: HubPassphraseStep::Ask,
        changed: false,
        older: false,
        remembers: true,
    }
}

fn told(kind: HubPassphraseKind, step: HubPassphraseStep<'_>) -> HubPassphraseView<'_> {
    HubPassphraseView { step, ..ask(kind) }
}

/// 팝업 하나와 거기에 적은 글.
struct Popup {
    window: Window,
    form: std::cell::RefCell<HubPassphraseForm>,
}

impl Popup {
    fn new(current: &str, first: &str, second: &str) -> Self {
        let mut form = HubPassphraseForm::default();
        form.fill(current, first, second, false);
        Self {
            window: Window::new(),
            form: form.into(),
        }
    }

    fn pass(
        &mut self,
        view: HubPassphraseView<'_>,
        events: Vec<egui::Event>,
        focus: bool,
    ) -> Option<HubPopupPress> {
        let form = &self.form;
        self.window.pass(events, &|ui, theme, _| {
            hub_passphrase(ui, theme, COPY, view, &mut form.borrow_mut(), focus)
        })
    }

    fn show(&mut self, view: HubPassphraseView<'_>) {
        self.pass(view, Vec::new(), false);
        self.pass(view, Vec::new(), false);
    }

    /// 같은 글이 제목에도 있으면 버튼은 마지막 것이다.
    fn press(&mut self, view: HubPassphraseView<'_>, label: &str) -> Option<HubPopupPress> {
        self.show(view);
        let last = self.window.rects(label).len() - 1;
        let form = &self.form;
        self.window.press(label, last, &|ui, theme, _| {
            hub_passphrase(ui, theme, COPY, view, &mut form.borrow_mut(), false)
        })
    }

    fn key(&mut self, view: HubPassphraseView<'_>, key: egui::Key) -> Option<HubPopupPress> {
        let event = |pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        self.pass(view, vec![event(true), event(false)], false)
    }

    fn focused(&self) -> Option<egui::Id> {
        self.window.ctx.memory(|m| m.focused())
    }
}

/// 상태마다 할 수 있는 일만 있고, 누르면 그 일과 누른 버튼을 돌려준다.
#[test]
fn the_area_offers_what_the_state_allows() {
    let slots = [slot(1, saved(None, None))];
    let every = [
        "pw_turn_on",
        "pw_enter",
        "pw_change",
        "pw_new_key",
        "pw_turn_off",
    ];
    for (sharing, offered) in [
        (HubSharing::Off, &[("pw_turn_on", TurnOn)][..]),
        (HubSharing::Locked, &[("pw_enter", Enter)]),
        (
            HubSharing::On,
            &[
                ("pw_change", Change),
                ("pw_new_key", NewKey),
                ("pw_turn_off", TurnOff),
            ],
        ),
    ] {
        let view = view(signed_in(shared(&slots, sharing)));
        let mut window = Window::new();
        window.page(&view);
        for key in every {
            let own = offered.iter().any(|(own, _)| *own == key);
            assert_eq!(window.shows(key), own, "{sharing:?}: {key}");
        }
        for (key, kind) in offered {
            let action = HubAction::Passphrase(*kind, HubFocus::Passphrase(*kind));
            assert_eq!(window.click(key, 0, &view), Some(action));
        }
        assert!(!window.shows("pw_needs_slots"));
    }
}

/// 이전 상태인 칸이 있으면 세 칸을 다시 저장하는 일은 끄고 까닭을 둔다. 암호 입력은 할 수 있다.
#[test]
fn an_older_slot_holds_back_all_but_entering_the_passphrase() {
    let slots = [slot(1, saved(None, None)), slot(2, HubSlotState::Older)];
    for (sharing, key) in [
        (HubSharing::Off, "pw_turn_on"),
        (HubSharing::On, "pw_change"),
        (HubSharing::On, "pw_new_key"),
        (HubSharing::On, "pw_turn_off"),
        (HubSharing::Locked, "pw_enter"),
    ] {
        let view = view(signed_in(shared(&slots, sharing)));
        let mut window = Window::new();
        let enters = sharing == HubSharing::Locked;
        assert_eq!(window.click(key, 0, &view).is_some(), enters, "{key}");
        assert_eq!(window.shows("pw_needs_slots"), !enters, "{key}");
    }
}

/// 잠긴 행은 암호 입력을 열고, 잠긴 계정의 다른 행은 저장할 수 있다.
#[test]
fn a_locked_row_asks_for_the_passphrase() {
    let slots = [
        slot(1, HubSlotState::Locked),
        slot(2, HubSlotState::Damaged),
    ];
    let view = view(signed_in(shared(&slots, HubSharing::Locked)));
    let mut window = Window::new();
    let unlock = HubAction::Passphrase(Enter, HubFocus::Unlock(1));
    assert_eq!(window.click("pw_enter", 0, &view), Some(unlock));
    assert_eq!(
        window.click("save_here", 0, &view),
        Some(HubAction::Save(2))
    );
    assert_eq!(window.rects("save_here").len(), 1);
}

/// 잃은 복구 키의 알림은 목록이 보일 때만, 다른 알림보다 위에 있다. 새 키를 만들 수 없으면 닫기만 있다.
#[test]
fn a_lost_key_is_told_above_the_other_notices() {
    let whole = [slot(1, saved(None, None))];
    let older = [slot(1, HubSlotState::Older)];
    for (slots, sharing, can_make) in [
        (&whole, HubSharing::On, true),
        (&whole, HubSharing::Locked, false),
        (&older, HubSharing::On, false),
    ] {
        let view = view(HubBody::SignedIn {
            account: ACCOUNT,
            key_gone: true,
            conflict: Some(HubConflict::default()),
            slots: shared(slots, sharing),
        });
        let mut window = Window::new();
        window.page(&view);
        window.assert_order(&["key_gone_title", "key_gone_body", "op_conflict", "slot(1)"]);
        let in_area = usize::from(sharing == HubSharing::On);
        let made = window
            .words()
            .iter()
            .filter(|w| **w == "pw_new_key")
            .count();
        assert_eq!(made, in_area + usize::from(can_make), "{sharing:?}");
        if can_make {
            let make = HubAction::Passphrase(NewKey, HubFocus::KeyGone);
            assert_eq!(window.click("pw_new_key", 0, &view), Some(make));
        }
        let close = window.click("unsure_close", 0, &view);
        assert_eq!(close, Some(HubAction::CloseKeyGone));
    }
    let hidden = HubBody::SignedIn {
        account: ACCOUNT,
        key_gone: true,
        conflict: None,
        slots: HubSlots::Loading,
    };
    let mut window = Window::new();
    window.page(&view(hidden));
    assert!(!window.shows("key_gone_title") && window.shows("sign_out"));
}

/// 칸이 모두 찼을 때만 확인할 수 있고, 다른 길로 가는 버튼은 지금 암호를 묻는 팝업에만 있다.
#[test]
fn each_popup_asks_for_what_its_work_needs() {
    for (kind, confirm, current, new) in [
        (Enter, "enter_confirm", true, false),
        (TurnOn, "on_confirm", false, true),
        (Change, "change_confirm", true, true),
        (NewKey, "new_key_confirm", true, false),
        (TurnOff, "off_confirm", true, false),
    ] {
        let label = if kind == Enter {
            "password"
        } else {
            "pw_current"
        };
        let mut popup = Popup::new("", "", "");
        assert_eq!(popup.press(ask(kind), confirm), None, "{kind:?}");
        for (key, own) in [
            (label, current),
            ("forgot", current),
            ("pw_new", new),
            ("pw_repeat", new),
            ("no_recovery", new),
        ] {
            assert_eq!(popup.window.shows(key), own, "{kind:?}: {key}");
        }
        for (now, first, second) in [("", LONG, LONG), ("now", "", LONG), ("now", LONG, "")] {
            let full =
                (!current || !now.is_empty()) && (!new || !first.is_empty() && !second.is_empty());
            let mut popup = Popup::new(now, first, second);
            let press = popup.press(ask(kind), confirm);
            assert_eq!(press.is_some(), full, "{kind:?}: {now} {first} {second}");
        }
        let mut popup = Popup::new("now", LONG, LONG);
        let press = popup.press(ask(kind), confirm);
        assert_eq!(press, Some(HubPopupPress::Confirm), "{kind:?}");
        assert_eq!(
            popup.press(ask(kind), "cancel"),
            Some(HubPopupPress::Cancel)
        );
        if current {
            assert_eq!(popup.press(ask(kind), "forgot"), Some(HubPopupPress::Side));
        }
    }
}

/// 짧거나 서로 다른 새 암호는 보내지 않고 까닭을 보인다. 길이는 글자 수로 센다.
#[test]
fn a_new_passphrase_that_cannot_be_used_is_not_sent() {
    let nine = "가나다라마바사아자";
    let ten = "가나다라마바사아자차";
    for (first, second, error) in [
        (nine, nine, Some("pw_short")),
        (ten, LONG, Some("pw_mismatch")),
        (ten, ten, None),
    ] {
        let mut popup = Popup::new("now", first, second);
        popup.show(ask(Change));
        for key in ["pw_short", "pw_mismatch"] {
            assert!(!popup.window.shows(key), "not before it was tried");
        }
        assert!(popup.window.shows("pw_min"));
        let press = popup.press(ask(Change), "change_confirm");
        assert_eq!(press.is_some(), error.is_none(), "{first}");
        popup.show(ask(Change));
        for key in ["pw_short", "pw_mismatch"] {
            assert_eq!(
                popup.window.shows(key),
                error == Some(key),
                "{first}: {key}"
            );
        }
    }
}

/// 틀렸다는 말은 다시 적으면 사라지고, 다시 눌러 또 틀리면 다시 보인다.
#[test]
fn a_wrong_passphrase_is_told_until_it_is_typed_again() {
    let wrong = told(TurnOff, HubPassphraseStep::Wrong);
    let mut popup = Popup::new("now", "", "");
    popup.pass(wrong, Vec::new(), true);
    popup.show(wrong);
    assert!(popup.window.shows("pw_wrong"));
    let typed = vec![egui::Event::Text("x".to_owned())];
    popup.pass(wrong, typed, false);
    popup.show(wrong);
    assert_eq!(popup.form.borrow().current().len(), 4);
    assert!(!popup.window.shows("pw_wrong"));
    let press = popup.press(wrong, "off_confirm");
    assert_eq!(press, Some(HubPopupPress::Confirm));
    popup.show(wrong);
    assert!(popup.window.shows("pw_wrong"));
}

/// 처리하는 동안 칸과 버튼이 모두 꺼지고 Enter도 듣지 않는다. 하는 일은 늦어질 때만 말한다.
#[test]
fn nothing_can_be_pressed_while_it_works() {
    for (kind, confirm, words) in [
        (Enter, "enter_confirm", "checking"),
        (TurnOn, "on_confirm", "encrypting"),
        (Change, "change_confirm", "encrypting"),
        (NewKey, "new_key_confirm", "new_key_working"),
        (TurnOff, "off_confirm", "off_working"),
    ] {
        for wait in [HIDDEN, SHOWN] {
            let view = told(kind, HubPassphraseStep::Working(wait));
            let mut popup = Popup::new("now", LONG, LONG);
            assert_eq!(popup.press(view, confirm), None, "{kind:?}");
            assert_eq!(popup.press(view, "cancel"), None, "{kind:?}");
            assert_eq!(popup.key(view, egui::Key::Enter), None, "{kind:?}");
            assert_eq!(popup.window.shows(words), wait.shown, "{kind:?}");
            assert!(!popup.window.shows("forgot"), "{kind:?}");
        }
    }
}

/// 처음 빈 칸에서 시작하고, 칸에서 누른 Enter는 켜진 확인 버튼이다. 그렇게 닫으면 키보드로 닫은 것이다.
#[test]
fn the_keyboard_starts_in_the_first_empty_field_and_confirms() {
    let view = ask(Change);
    let mut popup = Popup::new("now", "", "");
    popup.pass(view, Vec::new(), true);
    popup.show(view);
    let first = popup.focused().expect("a field");
    popup.pass(view, vec![egui::Event::Text(LONG.to_owned())], false);
    assert_eq!(popup.form.borrow().new_passphrase(), (LONG, ""));
    // 아직 보낼 수 없으면 적던 칸에 남는다.
    assert_eq!(popup.key(view, egui::Key::Enter), None);
    popup.show(view);
    assert_eq!(popup.focused(), Some(first));
    popup.form.borrow_mut().fill("now", LONG, LONG, false);
    assert_eq!(
        popup.key(view, egui::Key::Enter),
        Some(HubPopupPress::Confirm)
    );
    let keyboard = popup
        .window
        .pass(Vec::new(), &|ui, _, _| take_keyboard(ui, SharePage::Hub));
    assert!(keyboard);
}

/// 바뀌지 않은 까닭. 손상된 칸을 이미 비웠으면 그것도 말하고, 암호 입력에는 까닭만 있다.
#[test]
fn a_failure_says_what_is_known() {
    let failed = |reason, cleared| HubPassphraseStep::Failed { reason, cleared };
    let memory = Some(HubReason::Memory);
    let newer = |cleared| HubPassphraseStep::Newer {
        slots: &[1, 3],
        cleared,
    };
    for (kind, step, words) in [
        (
            Change,
            failed(memory, false),
            &["change_failed", "op_failed_desc(reason_memory)"][..],
        ),
        (
            TurnOn,
            failed(memory, true),
            &["on_failed", "op_failed_cleared(reason_memory)"],
        ),
        (
            TurnOff,
            failed(None, false),
            &["off_failed", "op_failed_desc()"],
        ),
        (
            NewKey,
            newer(false),
            &["new_key_failed", "op_newer_desc(slot(1), slot(3))"],
        ),
        (
            NewKey,
            newer(true),
            &["new_key_failed", "op_newer_cleared(slot(1), slot(3))"],
        ),
        (Enter, failed(memory, false), &["reason_memory"]),
    ] {
        let mut popup = Popup::new("now", LONG, LONG);
        popup.show(told(kind, step));
        popup.window.assert_order(words);
    }
}

/// 칸을 연 키를 저장하지 못했으면 켜짐 아래, 버튼과 다른 줄 위에서 말한다. 키가 없는 꺼짐과 잠김에는 없고, 로그인과는 따로다.
#[test]
fn a_key_that_was_not_stored_is_told_under_the_passphrase() {
    let older = [slot(1, saved(None, None)), slot(2, HubSlotState::Older)];
    for sharing in [HubSharing::On, HubSharing::Off, HubSharing::Locked] {
        for (login, key) in [(false, true), (true, false), (true, true), (false, false)] {
            let mut window = Window::new();
            window.page(&view(HubBody::SignedIn {
                account: HubAccountView {
                    memory_only: login,
                    key_memory_only: key,
                    ..ACCOUNT
                },
                key_gone: false,
                conflict: None,
                slots: shared(&older, sharing),
            }));
            let on = sharing == HubSharing::On;
            assert_eq!(window.shows("keystore"), login);
            assert_eq!(window.shows("pw_key_unsaved"), key && on, "{sharing:?}");
            if key && on {
                let order = [
                    "pw_on_desc",
                    "pw_key_unsaved",
                    "pw_needs_slots",
                    "pw_change",
                ];
                window.assert_order(&order);
            }
        }
    }
    for remembers in [true, false] {
        let mut popup = Popup::new("now", "", "");
        popup.show(HubPassphraseView {
            remembers,
            ..ask(Enter)
        });
        assert_eq!(popup.window.shows("enter_desc"), remembers);
    }
}

/// 암호 입력은 키가 바뀐 것과, 새 암호를 정하는 길이 막힌 것을 함께 말한다.
#[test]
fn entering_says_why_it_is_asked_and_what_is_held_back() {
    for (changed, older) in [(false, false), (true, false), (false, true)] {
        let view = HubPassphraseView {
            changed,
            older,
            ..ask(Enter)
        };
        let mut popup = Popup::new("now", "", "");
        assert_eq!(popup.press(view, "forgot").is_some(), !older);
        assert_eq!(popup.window.shows("enter_changed"), changed);
        assert_eq!(popup.window.shows("pw_needs_slots"), older);
        let press = popup.press(view, "enter_confirm");
        assert_eq!(press, Some(HubPopupPress::Confirm));
    }
}

/// 적은 글이 무엇이든 잰 높이는 실제로 그린 높이와 같다. 재는 동안에는 적은 글이 바뀌지 않는다.
#[test]
fn the_measured_height_follows_what_is_shown() {
    let mut heights = Vec::new();
    for (first, step) in [
        (LONG, HubPassphraseStep::Ask),
        ("short", HubPassphraseStep::Ask),
        (LONG, HubPassphraseStep::Wrong),
        (
            LONG,
            HubPassphraseStep::Failed {
                reason: Some(HubReason::Memory),
                cleared: true,
            },
        ),
    ] {
        let view = told(Change, step);
        let mut form = HubPassphraseForm::default();
        form.fill("now", first, LONG, true);
        let form = std::cell::RefCell::new(form);
        let draw = |ui: &mut egui::Ui, theme: &Theme, _: &mut String| {
            let mut form = form.borrow_mut();
            let width = theme.info_modal_width().value();
            let measured = hub_passphrase_height(ui, theme, COPY, view, &mut form, width);
            let drawn = ui.vertical(|ui| {
                ui.set_max_width(width);
                hub_passphrase(ui, theme, COPY, view, &mut form, false);
            });
            (measured, drawn.response.rect.height())
        };
        let mut window = Window::new();
        window.pass(Vec::new(), &draw);
        let (measured, taken) = window.pass(Vec::new(), &draw);
        assert!(
            (measured - taken).abs() < 1.0,
            "{step:?}: {measured} {taken}"
        );
        assert_eq!(form.borrow().new_passphrase(), (first, LONG));
        heights.push(measured);
    }
    assert!(heights[3] > heights[0] + 20.0, "{heights:?}");
}

/// 버튼이 한 줄에 들어가지 않으면 넘치는 것부터 다음 줄로 내리고, 낮은 창에서도 모두 보인다.
#[test]
fn buttons_that_do_not_fit_go_to_the_next_row() {
    const SIDE: &str = "forgot";
    const CANCEL: &str = "cancel";
    const CONFIRM: &str = "enter_confirm";
    let rows = |width: f32, height: f32| {
        let mut popup = Popup::new(LONG, "", "");
        popup.window.size = egui::vec2(width, height);
        popup.show(ask(Enter));
        let [side, cancel, confirm] = [SIDE, CANCEL, CONFIRM].map(|it| popup.window.rects(it)[0]);
        for button in [side, cancel, confirm] {
            let inside = button.left() >= 0.0 && button.right() <= width;
            assert!(inside && button.bottom() <= height, "{width} {button}");
        }
        assert_eq!(
            popup.press(ask(Enter), CONFIRM),
            Some(HubPopupPress::Confirm)
        );
        (side, cancel, confirm)
    };
    let (side, cancel, confirm) = rows(900.0, 600.0);
    assert_eq!((side.top(), cancel.top()), (cancel.top(), confirm.top()));

    // 글과 버튼 안쪽 여백 여섯은 들어가지만 간격과 팝업의 여백까지는 들어가지 않는다. 버튼 둘은 들어간다.
    let padding = 12.0 * 6.0;
    let needed = side.width() + cancel.width() + confirm.width() + padding;
    let (side, cancel, last) = rows(needed, 600.0);
    assert_eq!(side.top(), cancel.top());
    assert!(last.top() > cancel.bottom());
    assert!(
        (last.right() - cancel.right()).abs() < 2.0,
        "{side} {cancel} {last}"
    );

    let low = last.bottom() - 40.0;
    let (_, cancel, last) = rows(needed, low);
    assert!(last.top() > cancel.bottom());
}

const KEY: &str = "ABCDE-12345";

fn key_view() -> HubKeyView {
    HubKeyView {
        replaced: false,
        save_failed: false,
        saving: false,
    }
}

fn press_key(view: HubKeyView, kept: bool, label: &str) -> Option<HubKeyPress> {
    let form = std::cell::RefCell::new(HubKeyForm::new(KEY).kept(kept));
    Window::new().press(label, 0, &|ui, theme, _| {
        hub_recovery_key(ui, theme, COPY, view, &mut form.borrow_mut(), false)
    })
}

/// 간직했다고 한 뒤에만 끝낼 수 있다. 파일의 자리를 고르는 동안에는 끝낼 수도, 다시 고를 수도 없다.
#[test]
fn a_new_key_is_shown_until_it_is_kept() {
    for (saving, kept) in [(false, false), (false, true), (true, true)] {
        let view = HubKeyView {
            saving,
            ..key_view()
        };
        let done = (kept && !saving).then_some(HubKeyPress::Done);
        assert_eq!(press_key(view, kept, "done"), done, "{saving} {kept}");
        let save = (!saving).then_some(HubKeyPress::Save);
        assert_eq!(press_key(view, kept, "key_save"), save, "{saving} {kept}");
        assert_eq!(press_key(view, kept, "key_copy"), Some(HubKeyPress::Copy));
    }
    // 확인란을 누르면 켜진다.
    let form = std::cell::RefCell::new(HubKeyForm::new(KEY));
    let draw = |ui: &mut egui::Ui, theme: &Theme, _: &mut String| {
        hub_recovery_key(ui, theme, COPY, key_view(), &mut form.borrow_mut(), false)
    };
    let mut window = Window::new();
    assert_eq!(window.press("done", 0, &draw), None);
    window.press("key_ack", 0, &draw);
    assert_eq!(window.press("done", 0, &draw), Some(HubKeyPress::Done));
}

#[test]
fn the_key_popup_says_what_happened_to_the_old_key_and_the_file() {
    for (replaced, save_failed) in [(false, false), (true, false), (false, true)] {
        let view = HubKeyView {
            replaced,
            save_failed,
            saving: false,
        };
        let form = std::cell::RefCell::new(HubKeyForm::new(KEY));
        let mut window = Window::new();
        let draw = |ui: &mut egui::Ui, theme: &Theme, _: &mut String| {
            let mut form = form.borrow_mut();
            hub_recovery_key(ui, theme, COPY, view, &mut form, true);
            ui.memory(|m| m.focused())
        };
        window.pass(Vec::new(), &draw);
        let focused = window.pass(Vec::new(), &draw).expect("a focused button");
        let rect = window.ctx.read_response(focused).expect("a widget").rect;
        assert!(rect.contains(window.rects("key_copy")[0].center()));
        let desc = if replaced {
            "key_desc key_old"
        } else {
            "key_desc"
        };
        window.assert_order(&["key_title", desc, KEY, "key_copy", "key_ack", "done"]);
        assert_eq!(window.shows("key_save_failed"), save_failed);
    }
}

/// 적은 암호와 보이는 키는 `Debug`에 나오지 않는다.
#[test]
fn what_is_typed_and_shown_stays_out_of_debug() {
    const HIDDEN_PASS: &str = "PASS-WIDGET-31";
    let mut form = HubPassphraseForm::default();
    form.fill(HIDDEN_PASS, HIDDEN_PASS, HIDDEN_PASS, true);
    let key = HubKeyForm::new(HIDDEN_PASS);
    for (shown, harmless) in [
        (format!("{form:?}"), "checked: [true, true]"),
        (format!("{key:?}"), "kept: false"),
    ] {
        assert!(shown.contains(harmless), "{shown}");
        assert!(!shown.contains(HIDDEN_PASS), "{shown}");
    }
}
