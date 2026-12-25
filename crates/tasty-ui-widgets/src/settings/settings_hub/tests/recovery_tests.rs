//! 확인 불가, 손상된 칸, 복구, 모두 비우기의 팝업.

use super::*;
use std::cell::RefCell;

type Drawn<'a, R> = &'a dyn Fn(&mut egui::Ui, &Theme, &mut String) -> R;

const HELD: [Option<HubHeldKey>; 3] = [None, Some(HubHeldKey::First), Some(HubHeldKey::Next)];

fn unsure(ask: HubUnsureAsk, held: Option<HubHeldKey>) -> HubUnsureView<'static> {
    HubUnsureView {
        ask,
        checking: None,
        held,
        name: Some("NAME"),
        service: Some("SERVICE"),
    }
}

/// 처음 포커스를 받은 버튼의 글이 `label`인지 본다.
fn assert_focused(window: &mut Window, label: &str, draw: Drawn<'_, ()>) {
    window.pass(Vec::new(), draw);
    window.pass(Vec::new(), draw);
    let focused = window.ctx.memory(|m| m.focused()).expect("a focus");
    let rect = window.ctx.read_response(focused).expect("a widget").rect;
    let own = window.rects(label);
    assert!(
        own.iter().any(|own| rect.contains(own.center())),
        "{label}: {rect} {own:?}"
    );
}

/// 상태마다 버튼, 처음 포커스, 누른 것이 정한 대로다. 다른 버튼은 없다.
#[test]
fn an_unsure_change_offers_only_what_can_settle_it() {
    use HubUnsurePress as Press;
    use HubUnsureSignIn::{OpenFailed, Opening, Out, Waiting};
    const EVERY: [&str; 6] = [
        "unsure_close",
        "unsure_again",
        "sign_in_again",
        "cancel",
        "copy_address",
        "open_again",
    ];
    let check = HubUnsureAsk::Check(HubReason::Busy);
    let sign = HubUnsureAsk::SignIn;
    let waiting = [
        ("cancel", Press::CancelSignIn),
        ("copy_address", Press::CopyAddress),
        ("open_again", Press::OpenBrowserAgain),
    ];
    for held in HELD {
        for (ask, first, offered) in [
            (check, "unsure_again", &[("unsure_again", Press::Again)][..]),
            (
                sign(Out(None)),
                "sign_in_again",
                &[("sign_in_again", Press::SignIn)],
            ),
            (sign(Opening), "cancel", &[("cancel", Press::CancelSignIn)]),
            (sign(Waiting), "open_again", &waiting),
            (sign(OpenFailed), "copy_address", &waiting),
        ] {
            let mut offered = offered.to_vec();
            let settles = matches!(ask, HubUnsureAsk::Check(_) | HubUnsureAsk::SignIn(Out(_)));
            if held.is_none() && settles {
                offered.push(("unsure_close", Press::Close));
            }
            let view = unsure(ask, held);
            let draw = |ui: &mut egui::Ui, theme: &Theme, _: &mut String| {
                hub_unsure(ui, theme, COPY, view, false)
            };
            let mut window = Window::new();
            window.pass(Vec::new(), &draw);
            for key in EVERY {
                let own = offered.iter().any(|(own, _)| *own == key);
                assert_eq!(window.shows(key), own, "{ask:?} {held:?}: {key}");
            }
            for (key, press) in offered {
                assert_eq!(window.press(key, 0, &draw), Some(press), "{ask:?}");
            }
            assert_focused(&mut Window::new(), first, &|ui, theme, _| {
                hub_unsure(ui, theme, COPY, view, true);
            });
        }
    }
}

/// 확인하는 동안에는 아무것도 누를 수 없고, 앞의 로그인이 어떻게 끝났는지도 말하지 않는다.
#[test]
fn nothing_can_be_pressed_while_a_change_is_checked() {
    let ended = HubUnsureSignIn::Out(Some(HubSignInEnd::OtherAccount));
    for (ask, main) in [
        (HubUnsureAsk::Check(HubReason::Server), "unsure_again"),
        (HubUnsureAsk::SignIn(ended), "sign_in_again"),
    ] {
        for wait in [SHOWN, HIDDEN] {
            let view = HubUnsureView {
                checking: Some(wait),
                ..unsure(ask, None)
            };
            let draw = |ui: &mut egui::Ui, theme: &Theme, _: &mut String| {
                hub_unsure(ui, theme, COPY, view, false)
            };
            let mut window = Window::new();
            for key in [main, "unsure_close"] {
                assert_eq!(window.press(key, 0, &draw), None);
            }
            assert_eq!(window.shows("checking"), wait.shown);
            assert!(!window.shows("unsure_other"));
        }
    }
}

/// 본문은 까닭이나 계정을 말하고, 들고 있는 키가 있으면 그 말을 잇는다.
#[test]
fn an_unsure_change_says_why_and_with_which_account() {
    let sign = HubUnsureAsk::SignIn(HubUnsureSignIn::Out(None));
    let texts = |view: HubUnsureView<'_>| {
        let mut window = Window::new();
        window.pass(Vec::new(), &|ui, theme, _| {
            hub_unsure(ui, theme, COPY, view, false);
        });
        window.words().join("\n")
    };
    for (name, service, words) in [
        (Some("NAME"), Some("GitHub"), "unsure_expired(NAME|GitHub)"),
        (Some("NAME"), None, "unsure_expired_name(NAME)"),
        (None, Some("GitHub"), "unsure_expired_same"),
        (None, None, "unsure_expired_same"),
    ] {
        let view = HubUnsureView {
            name,
            service,
            ..unsure(sign, None)
        };
        assert!(texts(view).contains(words), "{}", texts(view));
    }
    let check = unsure(HubUnsureAsk::Check(HubReason::Busy), None);
    assert!(texts(check).contains("unsure_desc(reason_busy) unsure_check"));
    for (held, key) in [
        (None, None),
        (Some(HubHeldKey::First), Some("unsure_key_first")),
        (Some(HubHeldKey::Next), Some("unsure_key")),
    ] {
        let words = texts(unsure(sign, held));
        let told: Vec<_> = words
            .lines()
            .filter(|line| line.starts_with("unsure_key"))
            .collect();
        assert_eq!(told, key.into_iter().collect::<Vec<_>>());
    }
    for (end, key) in [
        (HubSignInEnd::OtherAccount, "unsure_other"),
        (HubSignInEnd::Canceled, "canceled"),
        (HubSignInEnd::Failed, "sign_failed"),
    ] {
        let ask = HubUnsureAsk::SignIn(HubUnsureSignIn::Out(Some(end)));
        assert!(texts(unsure(ask, None)).contains(key));
    }
}

/// 긴 이름은 줄을 바꿔 모두 보이고, 잰 높이가 그것을 담는다.
#[test]
fn a_long_account_name_is_shown_whole() {
    let name = "N".repeat(300);
    let ask = HubUnsureAsk::SignIn(HubUnsureSignIn::Out(None));
    let height = |name: &str| {
        let view = HubUnsureView {
            name: Some(name),
            ..unsure(ask, None)
        };
        let mut window = Window::new();
        window.pass(Vec::new(), &|ui, theme, _| {
            hub_unsure_height(ui, theme, COPY, view, 440.0)
        })
    };
    assert!(height(&name) > height("N") + 40.0);
    let view = HubUnsureView {
        name: Some(&name),
        ..unsure(ask, None)
    };
    let mut window = Window::new();
    window.size.x = 440.0;
    window.pass(Vec::new(), &|ui, theme, _| {
        hub_unsure(ui, theme, COPY, view, false);
    });
    let words = window.words().join("");
    assert_eq!(words.matches('N').count(), 300, "{words}");
    let shown = format!("{view:?}");
    assert!(
        shown.contains("SERVICE") && !shown.contains("NN"),
        "{shown}"
    );
}

/// 비울 칸과 저장 시각만 적고, 비우기 전까지 포커스는 취소에 있다.
#[test]
fn damaged_slots_are_named_before_they_are_cleared() {
    let slots = [
        slot(1, HubSlotState::Damaged),
        slot(3, HubSlotState::Damaged),
    ];
    let popup = |working, failed| HubPopup::Damaged {
        slots: &slots,
        working,
        failed,
    };
    let ask = popup(None, None);
    let draw =
        |ui: &mut egui::Ui, theme: &Theme, _: &mut String| hub_popup(ui, theme, COPY, ask, false);
    let mut window = Window::new();
    let confirm = "damaged_ask_confirm";
    assert_eq!(
        window.press(confirm, 0, &draw),
        Some(HubPopupPress::Confirm)
    );
    assert_eq!(
        window.press("cancel", 0, &draw),
        Some(HubPopupPress::Cancel)
    );
    window.assert_order(&[
        "damaged_ask_title",
        "damaged_ask_body",
        "slot(1)",
        "slot(3)",
    ]);
    assert!(window.shows("saved_at(time1)") && window.shows("saved_at(time3)"));
    assert!(!window.shows("slot(2)"));
    assert_focused(&mut Window::new(), "cancel", &|ui, theme, _| {
        hub_popup(ui, theme, COPY, ask, true);
    });

    // 실패한 뒤에도 같은 버튼이다.
    let failed = popup(None, Some(HubReason::Unreachable));
    let draw = |ui: &mut egui::Ui, theme: &Theme, _: &mut String| {
        hub_popup(ui, theme, COPY, failed, false)
    };
    let mut window = Window::new();
    assert_eq!(
        window.press(confirm, 0, &draw),
        Some(HubPopupPress::Confirm)
    );
    assert!(window.shows("clear_failed(reason_unreachable)"));

    let working = popup(Some(SHOWN), Some(HubReason::Unreachable));
    let draw = |ui: &mut egui::Ui, theme: &Theme, _: &mut String| {
        hub_popup(ui, theme, COPY, working, false)
    };
    let mut window = Window::new();
    for key in [confirm, "cancel"] {
        assert_eq!(window.press(key, 0, &draw), None);
    }
    assert!(window.shows("clearing") && !window.shows("clear_failed(reason_unreachable)"));
}

/// 확인란을 켜야 비울 수 있다. 처리하는 동안에는 아무것도 할 수 없다.
#[test]
fn starting_over_needs_the_checkbox() {
    let view = |step, readable| HubStartOverView { step, readable };
    let ask = HubStartOverStep::Ask;
    let failed = HubStartOverStep::Failed(Some(HubReason::Server));
    let working = HubStartOverStep::Working(SHOWN);
    for (step, understood, press) in [
        (ask, false, None),
        (ask, true, Some(HubPopupPress::Confirm)),
        (failed, false, None),
        (failed, true, Some(HubPopupPress::Confirm)),
        (working, true, None),
    ] {
        let form = RefCell::new(HubStartOverForm { understood });
        let draw = |ui: &mut egui::Ui, theme: &Theme, _: &mut String| {
            let form = &mut form.borrow_mut();
            hub_start_over(ui, theme, COPY, view(step, false), form, false)
        };
        let mut window = Window::new();
        assert_eq!(window.press("reset_confirm", 0, &draw), press, "{step:?}");
        let cancel = (step != working).then_some(HubPopupPress::Cancel);
        assert_eq!(window.press("cancel", 0, &draw), cancel, "{step:?}");
        assert_eq!(window.shows("clearing"), step == working);
        assert_eq!(window.shows("reset_failed"), step == failed);
        window.press("reset_ack", 0, &draw);
        let turned = if step == working {
            understood
        } else {
            !understood
        };
        assert_eq!(form.borrow().understood, turned, "{step:?}");
    }
    for readable in [false, true] {
        let form = RefCell::new(HubStartOverForm::default());
        let mut window = Window::new();
        assert_focused(&mut window, "cancel", &|ui, theme, _| {
            let form = &mut form.borrow_mut();
            hub_start_over(ui, theme, COPY, view(ask, readable), form, true);
        });
        assert_eq!(window.shows("reset_readable"), readable);
    }
}

/// 비우지 못한 까닭을 모르면 이번 시도의 말만 있다.
#[test]
fn a_failed_start_over_says_what_is_known() {
    for (reason, words) in [
        (Some(HubReason::Busy), "op_failed_desc(reason_busy)"),
        (None, "op_failed_desc()"),
    ] {
        let view = HubStartOverView {
            step: HubStartOverStep::Failed(reason),
            readable: false,
        };
        let form = RefCell::new(HubStartOverForm::default());
        let mut window = Window::new();
        window.pass(Vec::new(), &|ui, theme, _| {
            hub_start_over(ui, theme, COPY, view, &mut form.borrow_mut(), false);
        });
        assert!(window.shows(words), "{:?}", window.words());
    }
}

fn recover(
    form: &RefCell<HubRecoverForm>,
    step: HubRecoverStep,
) -> impl Fn(&mut egui::Ui, &Theme, &mut String) -> Option<HubPopupPress> {
    move |ui, theme, _| hub_recover(ui, theme, COPY, step, &mut form.borrow_mut(), false)
}

fn typed(key: &str) -> RefCell<HubRecoverForm> {
    let mut form = HubRecoverForm::default();
    form.fill(key);
    RefCell::new(form)
}

#[test]
fn the_recovery_key_is_asked_for() {
    let working = HubRecoverStep::Working(SHOWN);
    for (key, step, next, side, cancel) in [
        ("", HubRecoverStep::Ask, false, true, true),
        ("KEY", HubRecoverStep::Ask, true, true, true),
        ("KEY", HubRecoverStep::Typo, true, true, true),
        ("KEY", working, false, false, false),
    ] {
        let form = typed(key);
        let draw = recover(&form, step);
        let mut window = Window::new();
        let press = window.press("next", 0, &draw);
        assert_eq!(press, next.then_some(HubPopupPress::Confirm), "{step:?}");
        let press = window.press("cancel", 0, &draw);
        assert_eq!(press, cancel.then_some(HubPopupPress::Cancel), "{step:?}");
        assert_eq!(window.shows("lost_both"), side);
        assert_eq!(window.shows("checking"), !side);
        if side {
            let press = window.press("lost_both", 0, &draw);
            assert_eq!(press, Some(HubPopupPress::Side));
        }
    }
}

/// 틀렸다는 말은 키를 다시 적으면 사라지고, 다시 누르면 새 답을 보인다.
#[test]
fn a_wrong_recovery_key_is_told_until_it_is_typed_again() {
    for (step, words) in [
        (HubRecoverStep::Typo, "recover_typo"),
        (HubRecoverStep::Wrong, "recover_wrong"),
    ] {
        let form = typed("KEY");
        let draw = recover(&form, step);
        let mut window = Window::new();
        window.pass(Vec::new(), &draw);
        assert!(window.shows(words) && !window.shows("recover_hint"));
        window.pass(Vec::new(), &|ui, theme, _| {
            hub_recover(ui, theme, COPY, step, &mut form.borrow_mut(), true);
        });
        window.pass(vec![egui::Event::Text("8".to_owned())], &draw);
        window.pass(Vec::new(), &draw);
        assert!(!window.shows(words) && window.shows("recover_hint"));
        assert_eq!(form.borrow().key().len(), 4);
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let press = window.pass(vec![enter], &draw);
        assert_eq!(press, Some(HubPopupPress::Confirm));
        window.pass(Vec::new(), &draw);
        assert!(window.shows(words));
    }
}

/// 새 암호를 정하는 단계에서는 복구 키로 돌아갈 수 있다. 지금 암호는 묻지 않는다.
#[test]
fn the_new_passphrase_after_a_recovery_key_has_a_way_back() {
    const PASS: &str = "ten chars!";
    let view = |step| HubPassphraseView {
        kind: HubPassphraseKind::Recover,
        step,
        changed: false,
        older: false,
        remembers: true,
    };
    let form = RefCell::new(HubPassphraseForm::default());
    form.borrow_mut().fill("", PASS, PASS, false);
    let press = |step, label: &str| {
        let mut window = Window::new();
        let press = window.press(label, 0, &|ui, theme, _| {
            let form = &mut form.borrow_mut();
            hub_passphrase(ui, theme, COPY, view(step), form, false)
        });
        assert!(!window.shows("pw_current") && window.shows("recover_new_title"));
        press
    };
    let ask = HubPassphraseStep::Ask;
    assert_eq!(press(ask, "back"), Some(HubPopupPress::Side));
    assert_eq!(press(ask, "change_confirm"), Some(HubPopupPress::Confirm));
    let working = HubPassphraseStep::Working(SHOWN);
    assert_eq!(press(working, "change_confirm"), None);
}

/// 키 정보를 읽을 수 없을 때만 모두 비우기로 가는 버튼이 있다.
#[test]
fn only_unreadable_key_information_leads_to_starting_over() {
    for (slots, offered) in [
        (HubSlots::KeyBad, true),
        (HubSlots::KeyNewer, false),
        (HubSlots::Refused, false),
        (HubSlots::Stale, false),
        (HubSlots::Missing, false),
        (HubSlots::Failed(HubReason::Server), false),
    ] {
        let view = view(signed_in(slots));
        let mut window = Window::new();
        window.page(&view);
        assert_eq!(window.shows("start_over"), offered, "{slots:?}");
        let can = slots.button(HubFocus::StartOver).is_some();
        assert_eq!(can, offered, "{slots:?}");
        if offered {
            let action = window.click("start_over", 0, &view);
            assert_eq!(action, Some(HubAction::StartOver));
        }
    }
}

#[test]
fn a_typed_recovery_key_stays_out_of_debug() {
    let form = typed("KEY-WIDGET-47");
    let shown = format!("{:?}", form.borrow());
    assert!(shown.contains("retyped: false"), "{shown}");
    assert!(!shown.contains("WIDGET-47"), "{shown}");
}
