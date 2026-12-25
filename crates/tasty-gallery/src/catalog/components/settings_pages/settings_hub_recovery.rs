//! 설정 › 일반 › Tasty Hub에서 암호를 바꾸다 멈춘 뒤의 팝업과, 암호를 잊었을 때의 팝업(디자인
//! `gallery/overlays-windows/settings-hub.jsx`).

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    HubHeldKey, HubPassphraseKind, HubPassphraseStep, HubPassphraseView, HubPopup, HubReason,
    HubRecoverForm, HubRecoverStep, HubSignInEnd, HubSlot, HubSlotState, HubStartOverForm,
    HubStartOverStep, HubStartOverView, HubUnsureAsk, HubUnsureSignIn, HubUnsureView, hub_recover,
    hub_start_over, hub_unsure,
};

use super::settings_hub::{LONG_ACCOUNT, WAITED, bare, popup};
use super::settings_hub_passphrase::{EMPTY, KEY, NEW, card, passphrase};
use super::settings_share::{pair, screen, themes, with_copy};
use crate::catalog::spec::{self, StageVariant, TokenChip};

const TYPO: &str = "0004-1061-050P-3GG2-8A1C-60T3-GF6";
/// 형식은 맞는 다른 계정의 키.
const OTHER: &str = "7ZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZ*";
const LOW: LogicalPx = LogicalPx(320.0);
const HIGH: LogicalPx = LogicalPx(420.0);
const NEW_PASS: LogicalPx = LogicalPx(560.0);

const EXPIRED: HubUnsureAsk = HubUnsureAsk::SignIn(HubUnsureSignIn::Out(None));

fn unsure(ask: HubUnsureAsk, held: Option<HubHeldKey>) -> HubUnsureView<'static> {
    HubUnsureView {
        ask,
        checking: None,
        held,
        name: Some("Alex Morgan"),
        service: Some("GitHub"),
    }
}

fn ended(end: HubSignInEnd) -> HubUnsureAsk {
    HubUnsureAsk::SignIn(HubUnsureSignIn::Out(Some(end)))
}

fn draw_one_unsure(ui: &mut egui::Ui, th: &Theme, lang: &str, view: HubUnsureView<'_>) {
    card(ui, th, |ui| {
        with_copy(lang, |copy| hub_unsure(ui, th, copy, view, false));
    });
}

fn recover(ui: &mut egui::Ui, th: &Theme, lang: &str, (key, step): (&str, HubRecoverStep)) {
    let mut form = HubRecoverForm::with_id(ui.scope_id().with("recover"));
    form.fill(key);
    card(ui, th, |ui| {
        with_copy(lang, |copy| {
            hub_recover(ui, th, copy, step, &mut form, false)
        });
    });
}

/// `understood`는 확인란이다. 그릴 때마다 처음으로 돌아간다.
fn draw_start_over(
    ui: &mut egui::Ui,
    th: &Theme,
    lang: &str,
    (view, understood): (HubStartOverView, bool),
) {
    let mut form = HubStartOverForm { understood };
    card(ui, th, |ui| {
        with_copy(lang, |copy| {
            hub_start_over(ui, th, copy, view, &mut form, false)
        });
    });
}

fn start_over(step: HubStartOverStep, readable: bool) -> HubStartOverView {
    HubStartOverView { step, readable }
}

fn new_passphrase(step: HubPassphraseStep<'_>) -> HubPassphraseView<'_> {
    HubPassphraseView {
        kind: HubPassphraseKind::Recover,
        step,
        changed: false,
        older: false,
        remembers: true,
    }
}

fn damaged(n: u8) -> HubSlot {
    bare(n, "2026-12-14 08:15", HubSlotState::Damaged)
}

fn ask_damaged(slots: &[HubSlot], failed: Option<HubReason>) -> HubPopup<'_> {
    HubPopup::Damaged {
        slots,
        working: None,
        failed,
    }
}

/// Spec: 공유 암호를 바꾸다 멈춘 뒤.
pub fn draw_stopped(ui: &mut egui::Ui, theme: &Theme) {
    use HubUnsureSignIn::{OpenFailed, Opening, Waiting};
    let (first, next) = (Some(HubHeldKey::First), Some(HubHeldKey::Next));
    let one = [damaged(2)];
    let two = [damaged(1), damaged(2)];
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        let working = HubPopup::Damaged {
            slots: &two,
            working: Some(WAITED),
            failed: None,
        };
        for (label, shown) in [
            ("damaged slot, asked", ask_damaged(&one, None)),
            ("clearing two", working),
            (
                "clear not confirmed",
                ask_damaged(&one, Some(HubReason::Unreachable)),
            ),
        ] {
            pair(ui, theme, label, LOW, |ui, th| {
                popup(ui, th, "en", shown);
            });
        }
        let check = HubUnsureAsk::Check;
        let checking = |ask| HubUnsureView {
            checking: Some(WAITED),
            ..unsure(ask, next)
        };
        let account = |name, service| HubUnsureView {
            name,
            service,
            ..unsure(EXPIRED, None)
        };
        let sign_in = HubUnsureAsk::SignIn;
        for (label, view) in [
            (
                "first key held",
                unsure(check(HubReason::Unreachable), first),
            ),
            ("new key held", unsure(check(HubReason::Server), next)),
            (
                "too many requests after a lost answer",
                unsure(check(HubReason::Busy), next),
            ),
            ("checking", checking(check(HubReason::Unreachable))),
            ("nothing held", unsure(check(HubReason::Unreachable), None)),
            ("expired, key held", unsure(EXPIRED, next)),
            ("expired, nothing held", unsure(EXPIRED, None)),
            ("opening the browser", unsure(sign_in(Opening), next)),
            ("waiting for the browser", unsure(sign_in(Waiting), next)),
            ("browser not opened", unsure(sign_in(OpenFailed), next)),
            ("signed in, checking", checking(EXPIRED)),
            ("service not known", account(Some("Alex Morgan"), None)),
            ("no name", account(None, None)),
            ("long name", account(Some(LONG_ACCOUNT), Some("Google"))),
            (
                "different account",
                unsure(ended(HubSignInEnd::OtherAccount), next),
            ),
            (
                "sign-in not finished",
                unsure(ended(HubSignInEnd::Failed), first),
            ),
        ] {
            pair(ui, theme, label, HIGH, |ui, th| {
                draw_one_unsure(ui, th, "en", view);
            });
        }
    });
    spec::meta(
        ui,
        theme,
        &[
            (
                "damaged slots",
                "asked after the passphrase or key is right and before anything is sent \u{b7} Cancel has the first focus",
            ),
            (
                "not known",
                "Check again only reads \u{b7} neither Esc nor Close while a new recovery key is held",
            ),
            (
                "expired",
                "signs in here with the same account, then checks by itself",
            ),
        ],
        &[TokenChip::without_color("info-modal-width", "popup 440")],
    );
}

/// Spec: 암호를 잊었을 때.
pub fn draw_forgotten(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for (label, key, step) in [
            ("enter the key", "", HubRecoverStep::Ask),
            ("checking the key", KEY, HubRecoverStep::Working(WAITED)),
            ("a typo", TYPO, HubRecoverStep::Typo),
            ("opens nothing", OTHER, HubRecoverStep::Wrong),
        ] {
            pair(ui, theme, label, LOW, |ui, th| {
                recover(ui, th, "en", (key, step));
            });
        }
        let failed = |cleared| HubPassphraseStep::Failed {
            reason: Some(HubReason::Unreachable),
            cleared,
        };
        let newer = HubPassphraseStep::Newer {
            slots: &[3],
            cleared: false,
        };
        for (label, typed, step) in [
            ("new passphrase", EMPTY, HubPassphraseStep::Ask),
            ("new passphrase, failed", NEW, failed(false)),
            ("new passphrase, cleared, then failed", NEW, failed(true)),
            ("new passphrase, a newer slot", NEW, newer),
        ] {
            pair(ui, theme, label, NEW_PASS, |ui, th| {
                passphrase(ui, th, "en", new_passphrase(step), (typed, false));
            });
        }
        let failed = HubStartOverStep::Failed(Some(HubReason::Unreachable));
        let working = HubStartOverStep::Working(WAITED);
        for (label, step, readable, understood) in [
            ("clear all, asked", HubStartOverStep::Ask, false, false),
            (
                "clear all, can still open",
                HubStartOverStep::Ask,
                true,
                false,
            ),
            ("clear all, understood", HubStartOverStep::Ask, false, true),
            ("clear all, working", working, false, true),
            ("clear all, failed", failed, false, true),
        ] {
            pair(ui, theme, label, LOW, |ui, th| {
                let view = start_over(step, readable);
                draw_start_over(ui, th, "en", (view, understood));
            });
        }
    });
    spec::meta(
        ui,
        theme,
        &[
            (
                "typed key",
                "either case, hyphens and spaces ignored \u{b7} a typo is found before anything is tried",
            ),
            (
                "clear all",
                "the checkbox enables the button \u{b7} Cancel has the first focus",
            ),
        ],
        &[TokenChip::without_color("info-modal-width", "popup 440")],
    );
}

/// Spec: 같은 팝업을 네 언어로.
pub fn draw_languages(ui: &mut egui::Ui, theme: &Theme) {
    let [(_, mocha), _] = themes(theme);
    let slots = [damaged(2)];
    let (first, next) = (Some(HubHeldKey::First), Some(HubHeldKey::Next));
    let check = HubUnsureAsk::Check(HubReason::Unreachable);
    let views = [
        unsure(check, first),
        unsure(check, next),
        unsure(check, None),
        unsure(ended(HubSignInEnd::OtherAccount), next),
        HubUnsureView {
            service: None,
            ..unsure(HubUnsureAsk::SignIn(HubUnsureSignIn::Waiting), next)
        },
        HubUnsureView {
            name: None,
            service: None,
            ..unsure(HubUnsureAsk::SignIn(HubUnsureSignIn::OpenFailed), None)
        },
    ];
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for lang in ["en", "ko", "ja", "zh-Hans"] {
            let item = |ui: &mut egui::Ui, id: &str, height, draw: &dyn Fn(&mut egui::Ui)| {
                spec::wrap_item(ui, |ui| {
                    ui.push_id((lang, id), |ui| {
                        screen(ui, &mocha, &format!("{lang} \u{b7} {id}"), height, draw);
                    });
                });
            };
            for (at, view) in views.iter().enumerate() {
                item(ui, &format!("not known {at}"), HIGH, &|ui| {
                    draw_one_unsure(ui, &mocha, lang, *view);
                });
            }
            item(ui, "damaged", HIGH, &|ui| {
                let shown = ask_damaged(&slots, Some(HubReason::Unreachable));
                popup(ui, &mocha, lang, shown);
            });
            for (id, key, step) in [
                ("typo", "0004-1061", HubRecoverStep::Typo),
                ("opens nothing", OTHER, HubRecoverStep::Wrong),
            ] {
                item(ui, id, LOW, &|ui| {
                    recover(ui, &mocha, lang, (key, step));
                });
            }
            item(ui, "new passphrase", NEW_PASS, &|ui| {
                let view = new_passphrase(HubPassphraseStep::Ask);
                passphrase(ui, &mocha, lang, view, (EMPTY, false));
            });
            item(ui, "clear all", HIGH, &|ui| {
                let step = HubStartOverStep::Failed(Some(HubReason::Unreachable));
                draw_start_over(ui, &mocha, lang, (start_over(step, true), false));
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::components::primitives::painted::paint;

    /// 표본이 문구 키가 아니라 문구를 그린다.
    #[test]
    fn the_specimens_draw_words_not_keys() {
        let theme = tasty_themes::mocha_fallback();
        for draw in [draw_stopped, draw_forgotten, draw_languages] {
            let p = paint(|ui| draw(ui, &theme));
            assert!(p.texts.len() > 50, "{}", p.texts.len());
            let keys: Vec<_> = p
                .texts
                .iter()
                .map(|t| t.text.as_str())
                .filter(|t| t.contains("settings.hub.") || t.contains("settings.share."))
                .collect();
            assert!(keys.is_empty(), "{keys:?}");
        }
    }
}
