//! 설정 › 일반 › Tasty Hub의 공유 암호와 복구 키(디자인 `gallery/overlays-windows/settings-hub.jsx`).

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    HubBody, HubKeyForm, HubKeyView, HubPassphraseForm, HubPassphraseKind, HubPassphraseStep,
    HubPassphraseView, HubReason, HubSharing, HubSlot, HubSlotState, hub_passphrase,
    hub_recovery_key,
};

use super::settings_hub::{
    ALEX, TALL, WAITED, bare, daily, empty, frames, listed, locked_slots, page, signed_in, slots,
    view,
};
use super::settings_share::{pair, screen, themes, with_copy};
use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::catalog::widgets::dialog as kit;

pub(super) const KEY: &str = "0004-1061-050R-3GG2-8A1C-60T3-GF6";
const LONG: &str = "a1b2c3d4e5f6g7";
const OTHER: &str = "a1b2c3d4e5f6g78";
const POPUP: LogicalPx = LogicalPx(540.0);
const MIDDLE: LogicalPx = LogicalPx(420.0);
const LOW: LogicalPx = LogicalPx(320.0);

/// 지금 암호, 새 암호, 다시 적은 새 암호.
pub(super) type Typed = [&'static str; 3];

/// 표본 하나의 이름, 적은 글, 틀린 점을 보이는지, 단계.
type Case<'a> = (&'a str, Typed, bool, HubPassphraseStep<'a>);

pub(super) const EMPTY: Typed = ["", "", ""];
pub(super) const NEW: Typed = ["", LONG, LONG];
const BOTH: Typed = [LONG, OTHER, OTHER];
const NOW: Typed = [LONG, "", ""];
const WRONG: Typed = ["secret", "", ""];

fn failed(reason: HubReason) -> HubPassphraseStep<'static> {
    HubPassphraseStep::Failed {
        reason: Some(reason),
        cleared: false,
    }
}

fn newer(slots: &[u8]) -> HubPassphraseStep<'_> {
    HubPassphraseStep::Newer {
        slots,
        cleared: false,
    }
}

fn ask(kind: HubPassphraseKind, step: HubPassphraseStep<'_>) -> HubPassphraseView<'_> {
    HubPassphraseView {
        kind,
        step,
        changed: false,
        older: false,
        remembers: true,
    }
}

/// 팝업의 틀. 적은 글은 그릴 때마다 처음으로 돌아간다.
pub(super) fn card(ui: &mut egui::Ui, th: &Theme, draw: impl FnOnce(&mut egui::Ui)) {
    kit::region_sym(ui, th.spacing_lg, th.spacing_lg, |ui| {
        ui.vertical_centered(|ui| {
            kit::frame_card(ui, th, th.info_modal_width(), kit::panel_fill(th), draw);
        });
    });
}

pub(super) fn passphrase(
    ui: &mut egui::Ui,
    th: &Theme,
    lang: &str,
    view: HubPassphraseView<'_>,
    ([current, first, second], checked): (Typed, bool),
) {
    let mut form = HubPassphraseForm::with_id(ui.scope_id().with("passphrase"));
    form.fill(current, first, second, checked);
    card(ui, th, |ui| {
        with_copy(lang, |copy| {
            hub_passphrase(ui, th, copy, view, &mut form, false)
        });
    });
}

fn recovery_key(ui: &mut egui::Ui, th: &Theme, lang: &str, view: HubKeyView, kept: bool) {
    let mut form = HubKeyForm::with_id(ui.scope_id().with("recovery_key"), KEY).kept(kept);
    card(ui, th, |ui| {
        with_copy(lang, |copy| {
            hub_recovery_key(ui, th, copy, view, &mut form, false)
        });
    });
}

fn key(replaced: bool, save_failed: bool) -> HubKeyView {
    HubKeyView {
        replaced,
        save_failed,
        saving: false,
    }
}

fn cases(
    ui: &mut egui::Ui,
    theme: &Theme,
    kind: HubPassphraseKind,
    height: LogicalPx,
    cases: &[Case<'_>],
) {
    for (label, typed, checked, step) in cases {
        let label = format!("{kind:?} \u{b7} {label}");
        pair(ui, theme, &label, height, |ui, th| {
            passphrase(ui, th, "en", ask(kind, *step), (*typed, *checked));
        });
    }
}

fn one_older(first: HubSlot) -> [HubSlot; 3] {
    let older = bare(2, "2026-12-14 08:15", HubSlotState::Older);
    [first, older, empty(3)]
}

/// Spec: 공유 암호의 상태와 팝업.
pub fn draw_passphrase(ui: &mut egui::Ui, theme: &Theme) {
    let (plain, locked) = (slots(), locked_slots());
    let older = one_older(daily());
    let ask_first = HubPassphraseStep::Ask;
    let working = HubPassphraseStep::Working(WAITED);
    let wrong = HubPassphraseStep::Wrong;
    let area = |slots, sharing| view(signed_in(ALEX, listed(slots, sharing)));
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        frames(
            ui,
            theme,
            &[
                ("off", TALL, area(&plain, HubSharing::Off)),
                ("on", TALL, area(&plain, HubSharing::On)),
                ("locked", TALL, area(&locked, HubSharing::Locked)),
                ("on, one slot is older", TALL, area(&older, HubSharing::On)),
            ],
        );
        cases(
            ui,
            theme,
            HubPassphraseKind::TurnOn,
            POPUP,
            &[
                ("empty", EMPTY, false, ask_first),
                ("too short", ["", "secret", ""], true, ask_first),
                ("not the same", ["", LONG, OTHER], true, ask_first),
                ("encrypting", NEW, false, working),
                ("failed", NEW, false, failed(HubReason::Unreachable)),
                ("too many requests", NEW, false, failed(HubReason::Busy)),
                ("not enough memory", NEW, false, failed(HubReason::Memory)),
                ("a newer slot", NEW, false, newer(&[3])),
            ],
        );
        let cleared = HubPassphraseStep::Failed {
            reason: Some(HubReason::Unreachable),
            cleared: true,
        };
        let cleared_newer = HubPassphraseStep::Newer {
            slots: &[3],
            cleared: true,
        };
        cases(
            ui,
            theme,
            HubPassphraseKind::Change,
            LogicalPx(580.0),
            &[
                ("empty", EMPTY, false, ask_first),
                ("wrong", ["secret", LONG, LONG], false, wrong),
                ("encrypting", BOTH, false, working),
                ("failed", BOTH, false, failed(HubReason::Server)),
                ("a newer slot", BOTH, false, newer(&[3])),
                ("two newer slots", BOTH, false, newer(&[2, 3])),
                ("cleared, then failed", BOTH, false, cleared),
                ("cleared, then a newer slot", BOTH, false, cleared_newer),
            ],
        );
        for (kind, reason) in [
            (HubPassphraseKind::NewKey, HubReason::Server),
            (HubPassphraseKind::TurnOff, HubReason::Unreachable),
        ] {
            cases(
                ui,
                theme,
                kind,
                MIDDLE,
                &[
                    ("empty", EMPTY, false, ask_first),
                    ("wrong", WRONG, false, wrong),
                    ("working", NOW, false, working),
                    ("failed", NOW, false, failed(reason)),
                    ("a newer slot", NOW, false, newer(&[3])),
                ],
            );
        }
        let enter = HubPassphraseKind::Enter;
        cases(
            ui,
            theme,
            enter,
            LOW,
            &[
                ("empty", EMPTY, false, ask_first),
                ("checking", NOW, false, working),
                ("wrong", NOW, false, wrong),
                ("not enough memory", NOW, false, failed(HubReason::Memory)),
            ],
        );
        for (label, changed, older, remembers) in [
            ("the key has changed", true, false, true),
            ("another slot is older", false, true, true),
            ("can't be saved", false, false, false),
        ] {
            pair(ui, theme, label, LOW, |ui, th| {
                let view = HubPassphraseView {
                    changed,
                    older,
                    remembers,
                    ..ask(enter, HubPassphraseStep::Ask)
                };
                passphrase(ui, th, "en", view, (EMPTY, false));
            });
        }
    });
    spec::meta(
        ui,
        theme,
        &[
            (
                "fields",
                "hidden every time a popup opens \u{b7} at least 10 characters, no other rule",
            ),
            (
                "working",
                "fields and buttons off, the popup stays \u{b7} Enter and Esc do nothing",
            ),
        ],
        &[TokenChip::without_color("info-modal-width", "popup 440")],
    );
}

/// Spec: 새 복구 키와, 보이지 못하고 잃은 키의 알림.
pub fn draw_recovery_key(ui: &mut egui::Ui, theme: &Theme) {
    let (plain, locked) = (slots(), locked_slots());
    let older = one_older(daily());
    let gone = |slots, sharing| {
        view(HubBody::SignedIn {
            account: ALEX,
            key_gone: true,
            conflict: None,
            slots: listed(slots, sharing),
        })
    };
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for (label, shown, kept) in [
            ("first key", key(false, false), false),
            ("replaced an earlier one, checked", key(true, false), true),
            ("the file was not saved", key(false, true), false),
        ] {
            pair(ui, theme, label, LOW, |ui, th| {
                recovery_key(ui, th, "en", shown, kept);
            });
        }
        frames(
            ui,
            theme,
            &[
                ("the key was lost", TALL, gone(&plain, HubSharing::On)),
                ("lost, locked", TALL, gone(&locked, HubSharing::Locked)),
                ("lost, a slot is older", TALL, gone(&older, HubSharing::On)),
            ],
        );
    });
    spec::meta(
        ui,
        theme,
        &[
            (
                "key",
                "mono, centered, read-only \u{b7} selected when it gets the focus",
            ),
            (
                "way out",
                "Done, after the checkbox \u{b7} neither Esc nor a close button",
            ),
        ],
        &[
            TokenChip::without_color("info-modal-width", "popup 440"),
            TokenChip::without_color("font-size-max", "key 14"),
        ],
    );
}

/// Spec: 같은 팝업을 네 언어로.
pub fn draw_languages(ui: &mut egui::Ui, theme: &Theme) {
    use HubPassphraseKind::{Change, Enter, NewKey, TurnOff, TurnOn};
    let [(_, mocha), _] = themes(theme);
    let cleared_newer = HubPassphraseStep::Newer {
        slots: &[2, 3],
        cleared: true,
    };
    let cleared = HubPassphraseStep::Failed {
        reason: Some(HubReason::Server),
        cleared: true,
    };
    let shown = [
        (TurnOn, failed(HubReason::Unreachable)),
        (Change, failed(HubReason::Memory)),
        (Change, newer(&[3])),
        (NewKey, cleared_newer),
        (NewKey, cleared),
        (TurnOff, HubPassphraseStep::Wrong),
        (TurnOff, failed(HubReason::Server)),
        (Enter, failed(HubReason::Memory)),
    ];
    let locked = locked_slots();
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for lang in ["en", "ko", "ja", "zh-Hans"] {
            let item = |ui: &mut egui::Ui, id: &str, height, draw: &dyn Fn(&mut egui::Ui)| {
                spec::wrap_item(ui, |ui| {
                    ui.push_id((lang, id), |ui| {
                        screen(ui, &mocha, &format!("{lang} \u{b7} {id}"), height, draw);
                    });
                });
            };
            for (at, (kind, step)) in shown.iter().enumerate() {
                let height = if matches!(kind, TurnOn | Change) {
                    LogicalPx(660.0)
                } else {
                    LogicalPx(460.0)
                };
                item(ui, &format!("{kind:?} {at}"), height, &|ui| {
                    let typed = (EMPTY, false);
                    passphrase(ui, &mocha, lang, ask(*kind, *step), typed);
                });
            }
            item(ui, "changed on another device", LOW, &|ui| {
                let view = HubPassphraseView {
                    changed: true,
                    ..ask(Enter, HubPassphraseStep::Ask)
                };
                passphrase(ui, &mocha, lang, view, (EMPTY, false));
            });
            item(ui, "replaced key", MIDDLE, &|ui| {
                recovery_key(ui, &mocha, lang, key(true, true), false);
            });
            item(ui, "lost key", TALL, &|ui| {
                let body = HubBody::SignedIn {
                    account: ALEX,
                    key_gone: true,
                    conflict: None,
                    slots: listed(&locked, HubSharing::Locked),
                };
                page(ui, &mocha, lang, &view(body));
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
        for draw in [draw_passphrase, draw_recovery_key, draw_languages] {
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
