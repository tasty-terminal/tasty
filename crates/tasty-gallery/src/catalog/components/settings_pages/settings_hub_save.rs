//! 설정 › 일반 › Tasty Hub의 저장 화면과 저장이 남기는 말(디자인 `gallery/overlays-windows/settings-hub.jsx`).

use std::collections::BTreeSet;

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    HubLoss, HubNotSaved, HubPageView, HubPopup, HubReason, HubResult, HubResultKind, HubSaveForm,
    HubSaveMode, HubSaveMoved, HubSaveNotice, HubSaveStep, HubSaveView, HubSharing, HubSlot,
    HubSlotDiff, HubSlotList, HubSlotState, HubSlots, ShareImportCause, ShareThemeFolder,
    ShareWait, hub_popup_scrolled, hub_save, share_sections,
};

use super::settings_hub::{
    ALEX, DENIED, HALF, LONG_NAME, MOVED, PAGE, TALL, WAITED, bare, daily, damaged, empty, frames,
    full, import_failed, listed, locked_slots, newer_at, other_first, page, popup, popup_card,
    popups, result, signed_in, slots, unnamed, view,
};
use super::settings_share::{pair, screen, themes, with_copy};
use crate::catalog::spec::{self, StageVariant, TokenChip};

/// 알림과 섹션 목록까지 모두 들어가는 높이.
const WHOLE: LogicalPx = LogicalPx(1460.0);
/// 팝업이 다 들어가지 않는 창.
const LOW: LogicalPx = LogicalPx(460.0);
const DAILY: &str = "Daily setup";
const SIZE: &str = "4.6 MiB";
const PICK: &[&str] = &["theme", "keybindings", "notification"];

fn ids(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| (*id).to_owned()).collect()
}

fn form(name: &str, selected: &[&str], mode: HubSaveMode) -> HubSaveForm {
    HubSaveForm {
        selected: ids(selected).into_iter().collect::<BTreeSet<_>>(),
        mode,
        name: name.to_owned(),
    }
}

fn overwrite(name: &str, selected: &[&str]) -> HubSaveForm {
    form(name, selected, HubSaveMode::Overwrite)
}

fn fresh(name: &str, selected: &[&str]) -> HubSaveForm {
    form(name, selected, HubSaveMode::New)
}

/// 저장 화면 하나. 고른 것은 버린다.
struct Save {
    slot: HubSlot,
    form: HubSaveForm,
    notice: Option<HubSaveNotice>,
    encrypted: bool,
    saving: bool,
}

impl Save {
    fn new(slot: HubSlot, form: HubSaveForm) -> Self {
        Self {
            slot,
            form,
            notice: None,
            encrypted: false,
            saving: false,
        }
    }

    fn told(slot: HubSlot, form: HubSaveForm, notice: HubSaveNotice) -> Self {
        Self {
            notice: Some(notice),
            ..Self::new(slot, form)
        }
    }

    fn draw(&self, ui: &mut egui::Ui, th: &Theme, lang: &str) {
        let view = HubSaveView {
            slot: &self.slot,
            encrypted: self.encrypted,
            step: match self.saving {
                true => HubSaveStep::Saving(WAITED),
                false => HubSaveStep::Choose,
            },
            notice: self.notice.as_ref(),
            session: 1,
        };
        with_copy(lang, |copy| {
            hub_save(ui, th, copy, &view, &mut self.form.clone());
        });
    }
}

fn diff() -> HubSlotDiff {
    HubSlotDiff {
        added: ids(&["notification"]),
        changed: ids(&["keybindings"]),
        removed: ids(&["terminal_input", "appearance"]),
    }
}

fn loss(section: &str, platform: &str, count: Option<u64>, kinds: &[&str]) -> HubLoss {
    HubLoss {
        section: section.to_owned(),
        platform: platform.to_owned(),
        count,
        kinds: ids(kinds),
        more: false,
    }
}

/// 이름을 일부만 알거나 하나도 모른다.
fn unnamed_losses() -> [HubLoss; 2] {
    let some = HubLoss {
        more: true,
        ..loss("general", "macos", Some(3), &["Option as Meta"])
    };
    let none = HubLoss {
        more: true,
        ..loss("keybindings", "macos", Some(2), &[])
    };
    [some, none]
}

/// 섹션마다 한 행. 창에 다 들어가지 않는다.
fn many_losses() -> Vec<HubLoss> {
    let mixed = mixed_losses();
    share_sections()
        .map(|id| {
            let known = mixed.iter().find(|row| row.section == id).cloned();
            known.unwrap_or_else(|| loss(id, "macos", Some(0), &[]))
        })
        .collect()
}

fn general_lost() -> HubLoss {
    let kinds = ["Option as Meta", "Link click modifier"];
    loss("general", "macos", Some(2), &kinds)
}

fn mixed_losses() -> [HubLoss; 4] {
    [
        general_lost(),
        loss("keybindings", "macos", Some(1), &["Alt key mapping"]),
        loss("bars", "macos", None, &[]),
        loss("notification", "windows", Some(0), &[]),
    ]
}

fn nothing_lost() -> [HubLoss; 1] {
    [loss("language", "android", Some(0), &[])]
}

/// 저장 화면의 상태.
pub fn draw_save(ui: &mut egui::Ui, theme: &Theme) {
    let everything: Vec<&str> = share_sections().collect();
    let long_name = format!("{LONG_NAME} and more");
    let daily_form = || overwrite(DAILY, PICK);
    let unsure = |reason| Save::told(daily(), daily_form(), HubSaveNotice::Unsure(Some(reason)));
    let not_saved = |cause, form| Save::told(daily(), form, HubSaveNotice::NotSaved(cause));
    let large = |form| {
        let notice = HubSaveNotice::TooLarge(SIZE.to_owned());
        Save::told(daily(), form, notice)
    };
    let conflict = HubSaveNotice::Conflict;
    let screens = [
        ("empty", Save::new(empty(3), overwrite("", &everything))),
        ("overwrite", Save::new(daily(), daily_form())),
        ("start fresh", Save::new(daily(), fresh(DAILY, PICK))),
        (
            "encrypted",
            Save {
                encrypted: true,
                ..Save::new(daily(), daily_form())
            },
        ),
        ("newer format", Save::new(newer_at(3), overwrite("", PICK))),
        ("damaged", Save::new(damaged(), overwrite("", PICK))),
        (
            "the slot changed, overwrite",
            Save::told(other_first(), daily_form(), conflict(diff())),
        ),
        (
            "the slot changed, start fresh",
            Save::told(other_first(), fresh(DAILY, PICK), conflict(diff())),
        ),
        (
            "newer format now",
            Save::told(newer_at(1), daily_form(), conflict(HubSlotDiff::default())),
        ),
        (
            "cleared in the meantime",
            Save::told(empty(1), daily_form(), HubSaveNotice::Emptied),
        ),
        (
            "left out, start fresh",
            Save::told(
                daily(),
                fresh(DAILY, &["theme", "notification"]),
                HubSaveNotice::LeftOut(ids(&["keybindings"])),
            ),
        ),
        (
            "name too long",
            Save::new(full(), overwrite(&long_name, &everything)),
        ),
        ("nothing selected", Save::new(empty(3), overwrite("", &[]))),
    ];
    let tops = [
        (
            "saving",
            Save {
                saving: true,
                ..Save::new(daily(), daily_form())
            },
        ),
        ("not confirmed: unreachable", unsure(HubReason::Unreachable)),
        ("not confirmed: server", unsure(HubReason::Server)),
        (
            "not confirmed: too many requests after a lost answer",
            unsure(HubReason::Busy),
        ),
        (
            "too many requests: not saved",
            not_saved(HubNotSaved::Reason(HubReason::Busy), daily_form()),
        ),
        (
            "no connection: not saved",
            not_saved(HubNotSaved::Reason(HubReason::Unreachable), daily_form()),
        ),
        ("over 4 MiB, sections kept", large(daily_form())),
        ("over 4 MiB", large(overwrite(DAILY, &everything))),
        (
            "none",
            not_saved(HubNotSaved::Nothing, overwrite(DAILY, &["keybindings"])),
        ),
        (
            "not made",
            not_saved(HubNotSaved::NotMade(Some(DENIED.to_owned())), daily_form()),
        ),
    ];
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        let whole = screens.iter().map(|shown| (WHOLE, shown));
        let half = tops.iter().map(|shown| (HALF, shown));
        for (height, (label, save)) in whole.chain(half) {
            pair(ui, theme, label, height, |ui, th| save.draw(ui, th, "en"));
        }
        let unknown = loss("bars", "macos", None, &[]);
        popups(
            ui,
            theme,
            &[
                ("values lost", HALF, HubPopup::Loss(&[general_lost()])),
                ("none lost", HALF, HubPopup::Loss(&nothing_lost())),
                ("not countable", HALF, HubPopup::Loss(&[unknown])),
                ("mixed", HALF, HubPopup::Loss(&mixed_losses())),
                ("not all named", HALF, HubPopup::Loss(&unnamed_losses())),
                ("many rows", LOW, HubPopup::Loss(&many_losses())),
            ],
        );
        pair(ui, theme, "many rows, scrolled", LOW, |ui, th| {
            let rows = many_losses();
            popup_card(ui, th, |ui| {
                with_copy("en", |copy| {
                    hub_popup_scrolled(ui, th, copy, HubPopup::Loss(&rows), 0.55)
                });
            });
        });
        popups(
            ui,
            theme,
            &[
                ("newer format", HALF, HubPopup::Replace(&newer_at(3))),
                ("damaged", HALF, HubPopup::Replace(&damaged())),
            ],
        );
    });
    spec::meta(
        ui,
        theme,
        &[
            (
                "order",
                "notice \u{b7} who can read it \u{b7} In this slot now \u{b7} How to save \u{b7} After saving \u{b7} name \u{b7} sections",
            ),
            (
                "choice",
                "radiogroup of two cards, each half the column \u{b7} chosen: accent-primary border and check \u{b7} arrow keys move it",
            ),
            (
                "button",
                "Save to slot primary sm at the right of the back bar \u{b7} off with no section, a name too long, or while saving",
            ),
            (
                "a slot that can't be shown",
                "newer format or damaged: asked after every press \u{b7} Cancel first focus, Save anyway danger",
            ),
            (
                "more rows than fit",
                "a popup leaves space-lg 16 above and under \u{b7} what is between the title and the buttons scrolls, also with the arrows, Page Up and Page Down \u{b7} the scrollbar shows for as long as a part is out of view \u{b7} the space-sm 8 under the title doesn't scroll",
            ),
            (
                "to its top",
                "a new notice scrolls the screen up \u{b7} focus to Back when the slot or the selection changed, else to Save to slot",
            ),
        ],
        &[
            TokenChip::without_color("field-width-xl", "slot name 320"),
            TokenChip::without_color("label-detail-gap", "card name to its line 2"),
        ],
    );
}

fn left_out(n: u8) -> HubResult {
    let kind = HubResultKind::Saved {
        left_out: ids(&["keybindings", "terminal_input"]),
        kept: true,
        repaired: Vec::new(),
    };
    result(1, n, None, kind)
}

fn repaired() -> Vec<String> {
    ids(&["general", "appearance", "bars"])
}

fn changed() -> HubResult {
    let kind = HubResultKind::Saved {
        left_out: Vec::new(),
        kept: false,
        repaired: repaired(),
    };
    result(2, 1, None, kind)
}

fn both() -> HubResult {
    let kind = HubResultKind::Saved {
        left_out: ids(&["keybindings", "terminal_input"]),
        kept: false,
        repaired: repaired(),
    };
    result(3, 2, None, kind)
}

/// 첫 칸에 저장하려던 것의 결과.
fn first(id: u64, kind: HubResultKind) -> HubResult {
    result(id, 1, Some(DAILY), kind)
}

fn moved(id: u64, moved: HubSaveMoved) -> HubResult {
    first(id, HubResultKind::SaveMoved(moved))
}

fn unknown(id: u64) -> HubResult {
    first(id, HubResultKind::SaveUnsure(None))
}

/// 한 번 보낸 저장이 거절돼, 저장되지 않은 것은 확실하다.
fn refused(id: u64) -> HubResult {
    first(id, HubResultKind::NotSaved(HubNotSaved::Check))
}

fn no_key(id: u64) -> HubResult {
    first(id, HubResultKind::NotSaved(HubNotSaved::NoKey))
}

/// 창이 닫힌 사이 끝난 것들. 다음에 페이지를 열 때 보인다.
fn later() -> [(&'static str, Vec<HubResult>); 5] {
    let get_failed = || first(2, HubResultKind::GetFailed(HubReason::Server));
    let themes = ShareImportCause::Themes(ShareThemeFolder {
        folder: "~/.tasty/themes".to_owned(),
        words: DENIED.to_owned(),
    });
    let not_made = HubNotSaved::NotMade(Some(DENIED.to_owned()));
    let unsure = HubResultKind::SaveUnsure(Some(HubReason::Unreachable));
    [
        (
            "save not confirmed, import failed",
            vec![first(1, unsure), first(2, import_failed())],
        ),
        (
            "the slot changed, the settings here changed",
            vec![
                moved(1, HubSaveMoved::Changed),
                first(2, HubResultKind::ImportFailed(ShareImportCause::Changed)),
            ],
        ),
        (
            "over 4 MiB, not loaded",
            vec![
                first(1, HubResultKind::TooLarge(SIZE.to_owned())),
                get_failed(),
            ],
        ),
        (
            "nothing sent, theme folder",
            vec![
                result(1, 3, None, HubResultKind::NotSaved(not_made)),
                result(2, 2, None, HubResultKind::ImportFailed(themes)),
            ],
        ),
        (
            "nothing sent, not asked",
            vec![first(1, HubResultKind::NotSaved(HubNotSaved::NotAsked))],
        ),
    ]
}

/// 저장하는 칸이 있는 목록.
fn waiting<'a>(
    slots: &'a [HubSlot],
    clearing: &'a [(u8, ShareWait)],
    saving: &'a [(u8, ShareWait)],
) -> HubSlots<'a> {
    HubSlots::List(HubSlotList {
        slots,
        sharing: HubSharing::Off,
        clearing,
        saving,
        getting: None,
    })
}

/// 저장이 끝난 뒤 페이지에 남는 말.
pub fn draw_results(ui: &mut egui::Ui, theme: &Theme) {
    let (plain, locked) = (slots(), locked_slots());
    let cleared = [empty(1), unnamed(), empty(3)];
    let newer_first = [newer_at(1), unnamed(), empty(3)];
    let list = listed(&plain, HubSharing::Off);
    let no_list = HubSlots::Failed(HubReason::Unreachable);
    let locked = || listed(&locked, HubSharing::Locked);
    let told = |results, slots| HubPageView {
        results,
        ..view(signed_in(ALEX, slots))
    };
    let conflict = [moved(1, HubSaveMoved::Changed)];
    let emptied = [moved(1, HubSaveMoved::Emptied)];
    let keys = [moved(1, HubSaveMoved::Keys)];
    let not_known = [unknown(1)];
    let four = [
        moved(1, HubSaveMoved::Changed),
        moved(2, HubSaveMoved::Emptied),
        moved(3, HubSaveMoved::Keys),
        refused(4),
    ];
    let no_key = [no_key(1)];
    let (left_out, changed, both) = ([left_out(1)], [changed()], [both()]);
    let later = later();
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        frames(
            ui,
            theme,
            &[
                (
                    "a save goes on",
                    PAGE,
                    view(signed_in(ALEX, waiting(&plain, &[], &[(1, WAITED)]))),
                ),
                (
                    "two saves go on",
                    PAGE,
                    view(signed_in(
                        ALEX,
                        waiting(&plain, &[], &[(1, WAITED), (3, WAITED)]),
                    )),
                ),
                ("left out", TALL, told(&left_out, list)),
                ("values changed", TALL, told(&changed, list)),
                ("both", TALL, told(&both, list)),
                (later[0].0, TALL, told(&later[0].1, list)),
                (later[1].0, TALL, told(&later[1].1, list)),
                (later[2].0, TALL, told(&later[2].1, list)),
                (later[3].0, TALL, told(&later[3].1, list)),
                (later[4].0, TALL, told(&later[4].1, list)),
                ("the slot changed", TALL, told(&conflict, list)),
                (
                    "the slot was cleared",
                    TALL,
                    told(&emptied, listed(&cleared, HubSharing::Off)),
                ),
                ("passphrase changed", TALL, told(&keys, locked())),
                ("the list did not load", TALL, told(&four, no_list)),
                (
                    "cause not known, the list loaded later",
                    TALL,
                    told(&not_known, list),
                ),
                (
                    "the slot is being cleared",
                    TALL,
                    told(&conflict, waiting(&plain, &[(1, WAITED)], &[])),
                ),
                (
                    "newer format now",
                    TALL,
                    told(&conflict, listed(&newer_first, HubSharing::Off)),
                ),
                ("locked later", TALL, told(&conflict, locked())),
                ("no slot is listed", TALL, told(&not_known, HubSlots::Stale)),
                (
                    "not saved, no key here any more",
                    TALL,
                    told(&no_key, locked()),
                ),
                (
                    "the passphrase was entered after that",
                    TALL,
                    told(&no_key, listed(&plain, HubSharing::On)),
                ),
            ],
        );
    });
    spec::meta(
        ui,
        theme,
        &[
            (
                "title",
                "what had changed when the save ended \u{b7} it stays",
            ),
            (
                "text",
                "picked while drawing, from what the slot's row shows now",
            ),
        ],
        &[],
    );
}

/// 언어마다 긴 저장 화면과 결과.
pub fn draw_languages(ui: &mut egui::Ui, theme: &Theme) {
    let [(_, mocha), _] = themes(theme);
    let long_name = format!("{LONG_NAME} and more");
    let saves = [
        (
            "after a conflict",
            Save::told(
                other_first(),
                fresh(DAILY, PICK),
                HubSaveNotice::Conflict(diff()),
            ),
        ),
        (
            "cleared in the meantime",
            Save::told(empty(1), overwrite(DAILY, PICK), HubSaveNotice::Emptied),
        ),
        (
            "over 4 MiB",
            Save::told(
                daily(),
                overwrite("", PICK),
                HubSaveNotice::TooLarge(SIZE.to_owned()),
            ),
        ),
        ("damaged", Save::new(damaged(), overwrite("", PICK))),
        ("newer format", Save::new(newer_at(3), overwrite("", PICK))),
        ("name too long", Save::new(full(), fresh(&long_name, PICK))),
        (
            "none",
            Save::told(
                daily(),
                overwrite("", PICK),
                HubSaveNotice::NotSaved(HubNotSaved::Nothing),
            ),
        ),
        (
            "left out",
            Save::told(
                daily(),
                fresh("", &["theme"]),
                HubSaveNotice::LeftOut(ids(&["keybindings"])),
            ),
        ),
    ];
    let plain = slots();
    let locked = locked_slots();
    let shut = [
        newer_at(1),
        unnamed(),
        bare(3, "2026-12-14 08:15", HubSlotState::Damaged),
    ];
    let done = [left_out(1), changed(), both()];
    let ends: Vec<HubResult> = later()
        .into_iter()
        .flat_map(|(_, results)| results)
        .chain([
            moved(0, HubSaveMoved::Emptied),
            moved(0, HubSaveMoved::Keys),
            unknown(0),
        ])
        .zip(1..)
        .map(|(result, id)| HubResult { id, ..result })
        .collect();
    let hidden = [
        moved(1, HubSaveMoved::Changed),
        result(2, 3, None, HubResultKind::SaveMoved(HubSaveMoved::Changed)),
    ];
    let no_key = [
        moved(1, HubSaveMoved::Changed),
        moved(2, HubSaveMoved::Keys),
        no_key(3),
    ];
    let unread = [
        moved(1, HubSaveMoved::Changed),
        moved(2, HubSaveMoved::Emptied),
        moved(3, HubSaveMoved::Keys),
        refused(4),
    ];
    let list = listed(&plain, HubSharing::Off);
    let pages: [(&str, LogicalPx, &[HubResult], HubSlots<'_>); 5] = [
        ("saved", MOVED, &done, list),
        ("ended", WHOLE, &ends, list),
        (
            "can't be shown here",
            TALL,
            &hidden,
            waiting(&shut, &[], &[(2, WAITED)]),
        ),
        ("locked", TALL, &no_key, listed(&locked, HubSharing::Locked)),
        (
            "the list did not load",
            TALL,
            &unread,
            HubSlots::Failed(HubReason::Busy),
        ),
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
            for (label, save) in &saves {
                item(ui, label, TALL, &|ui| save.draw(ui, &mocha, lang));
            }
            for (label, height, results, slots) in &pages {
                item(ui, label, *height, &|ui| {
                    let shown = HubPageView {
                        results,
                        ..view(signed_in(ALEX, *slots))
                    };
                    page(ui, &mocha, lang, &shown);
                });
            }
            item(ui, "mixed losses", HALF, &|ui| {
                popup(ui, &mocha, lang, HubPopup::Loss(&mixed_losses()));
            });
            item(ui, "nothing lost", HALF, &|ui| {
                popup(ui, &mocha, lang, HubPopup::Loss(&nothing_lost()));
            });
            item(ui, "not all named", HALF, &|ui| {
                popup(ui, &mocha, lang, HubPopup::Loss(&unnamed_losses()));
            });
            item(ui, "replace", HALF, &|ui| {
                popup(ui, &mocha, lang, HubPopup::Replace(&newer_at(3)));
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::components::primitives::painted::paint;

    /// 표본이 문구 키가 아니라 네 언어의 문구를 그린다.
    #[test]
    fn the_specimens_draw_words_not_keys() {
        let theme = tasty_themes::mocha_fallback();
        for draw in [draw_save, draw_results, draw_languages] {
            let p = paint(|ui| draw(ui, &theme));
            assert!(p.texts.len() > 200);
            let mut words = p.texts.iter().map(|t| t.text.as_str());
            let key = words.find(|t| t.contains("settings.hub.") || t.contains("settings.share."));
            assert_eq!(key, None);
        }
    }

    /// 사라지는 값이 하나면 단수 문구를, 둘이면 복수 문구를 고른다.
    #[test]
    fn a_single_lost_value_reads_in_the_singular() {
        let theme = tasty_themes::mocha_fallback();
        for (lang, one, two) in [
            ("en", "1 value: C", "2 values: C, D"),
            ("ko", "값 1개: C", "값 2개: C, D"),
            ("ja", "1 個の値：C", "2 個の値：C、D"),
            ("zh-Hans", "1 个值：C", "2 个值：C、D"),
        ] {
            for (kinds, line) in [(&["C"][..], one), (&["C", "D"], two)] {
                let rows = [loss("general", "macos", Some(kinds.len() as u64), kinds)];
                let p = paint(|ui| popup(ui, &theme, lang, HubPopup::Loss(&rows)));
                let words: Vec<&str> = p.texts.iter().map(|t| t.text.as_str()).collect();
                assert!(words.contains(&line), "{line:?} is not in {words:?}");
            }
        }
    }
}
