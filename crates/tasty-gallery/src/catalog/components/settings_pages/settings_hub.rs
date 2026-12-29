//! 설정 › 일반 › Tasty Hub(디자인 `gallery/overlays-windows/settings-hub.jsx`). 본체와 같은 공용 `hub_*` 화면을 그린다.
//! 누른 것은 버리므로 표본은 처음 상태를 유지한다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    HubAccountView, HubBody, HubConflict, HubDeviceCheck, HubDeviceView, HubForget, HubHeldKey,
    HubItems, HubMoved, HubPageView, HubPopup, HubPopupStep, HubReason, HubRecordProblem,
    HubRecordUnsaved, HubResult, HubResultKind, HubResultSlot, HubSharing, HubSignIn, HubSignInEnd,
    HubSlot, HubSlotList, HubSlotSaved, HubSlotState, HubSlots, ShareImportCause, ShareImportKind,
    ShareImportPhase, ShareImportRow, ShareReady, ShareSource, ShareUnsavedFor, ShareUnsavedPhase,
    ShareWait, hub_page, hub_popup, share_sections,
};

use super::help_views::{HelpView, help_views};
use super::settings_share::{
    NOT_SAVED, import_from, mixed_rows, pair, partly_saved, screen, themes, unsaved, with_copy,
};
use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::catalog::widgets::dialog as kit;
use crate::i18n::t_lang_fill;

/// 기다린다는 문구가 나온 뒤의 모양.
pub(super) const WAITED: ShareWait = ShareWait { shown: true };
/// 시스템이 준 문구. 번역하지 않는다.
pub(super) const DENIED: &str = "Permission denied (os error 13)";
const FULL_DISK: &str = "No space left on device (os error 28)";
const KEPT: &str = "Item could not be deleted: the key store is locked";
const SHUT: &str = "Access to the key store was denied: the collection is locked";
const NO_THREAD: &str = "Resource temporarily unavailable (os error 11)";
const GONE: &str = "The name org.freedesktop.secrets was not provided by any .service files";
pub(super) const LONG_ACCOUNT: &str = "Observatory Terminal Configuration and Tooling Team of the Northern Field Stations, Second Building";
const LONG_DEVICE: &str = "Conference room build machine by the third floor window, shared.";
pub(super) const LONG_NAME: &str = "Quiet evening setup, wide screen";
const TABBED: &str = "\tDesk PC";
const HIDDEN: &str = "Desk\u{202e} PC";
const DESK: &str = "Desk PC";

pub(super) const PAGE: LogicalPx = LogicalPx(620.0);
pub(super) const TALL: LogicalPx = LogicalPx(760.0);
pub(super) const HALF: LogicalPx = LogicalPx(420.0);
pub(super) const MOVED: LogicalPx = LogicalPx(1080.0);
const SHORT: LogicalPx = LogicalPx(260.0);

pub(super) const ALEX: HubAccountView<'static> = HubAccountView {
    name: Some("Alex Morgan"),
    service: Some("GitHub"),
    memory_only: false,
    key_memory_only: false,
};
const NOBODY: HubAccountView<'static> = HubAccountView {
    name: None,
    service: None,
    memory_only: false,
    key_memory_only: false,
};

/// 기기 이름의 판정은 본체가 준다. 표본은 고정한 답을 보인다.
fn check(typed: &str) -> HubDeviceCheck {
    match typed {
        TABBED | HIDDEN => HubDeviceCheck::BadCharacters,
        long if long.chars().count() > 64 => HubDeviceCheck::TooLong,
        _ => HubDeviceCheck::Ready,
    }
}

fn same(_: &str) -> HubDeviceCheck {
    HubDeviceCheck::Same
}

pub(super) fn view(body: HubBody<'_>) -> HubPageView<'_> {
    HubPageView {
        body,
        link_left: false,
        items_left: None,
        record_unsaved: None,
        sign_out_failed: None,
        results: &[],
        device: HubDeviceView {
            saved: "",
            check: &same,
        },
        focus: &[],
        to_top: false,
    }
}

fn with_device(view: HubPageView<'_>) -> HubPageView<'_> {
    let device = HubDeviceView {
        saved: DESK,
        ..view.device
    };
    HubPageView { device, ..view }
}

pub(super) fn page(ui: &mut egui::Ui, th: &Theme, lang: &str, view: &HubPageView<'_>) {
    let mut typed = view.device.saved.to_owned();
    with_copy(lang, |copy| hub_page(ui, th, copy, view, &mut typed));
}

fn typed(ui: &mut egui::Ui, th: &Theme, words: &str) {
    let mut view = view(signed_in(NOBODY, HubSlots::Loading));
    view.device.check = &check;
    let mut words = words.to_owned();
    with_copy("en", |copy| hub_page(ui, th, copy, &view, &mut words));
}

pub(super) fn popup(ui: &mut egui::Ui, th: &Theme, lang: &str, popup: HubPopup<'_>) {
    popup_card(ui, th, |ui| {
        with_copy(lang, |copy| hub_popup(ui, th, copy, popup, false));
    });
}

pub(super) fn popup_card(ui: &mut egui::Ui, th: &Theme, content: impl FnOnce(&mut egui::Ui)) {
    kit::region_sym(ui, th.spacing_lg, th.spacing_lg, |ui| {
        ui.vertical_centered(|ui| {
            kit::frame_card(ui, th, th.info_modal_width(), kit::panel_fill(th), content);
        });
    });
}

pub(super) fn signed_in<'a>(account: HubAccountView<'a>, slots: HubSlots<'a>) -> HubBody<'a> {
    HubBody::SignedIn {
        account,
        key_gone: false,
        conflict: None,
        slots,
    }
}

pub(super) fn listed(slots: &[HubSlot], sharing: HubSharing) -> HubSlots<'_> {
    HubSlots::List(HubSlotList {
        slots,
        sharing,
        clearing: &[],
        saving: &[],
        getting: None,
    })
}

fn saved(
    n: u8,
    at: &str,
    name: Option<&str>,
    (platform, device): (&str, Option<&str>),
    sections: &[&str],
) -> HubSlot {
    HubSlot {
        n,
        at: at.to_owned(),
        state: HubSlotState::Saved(HubSlotSaved {
            name: name.map(str::to_owned),
            platform: platform.to_owned(),
            device: device.map(str::to_owned),
            sections: sections.iter().map(|id| (*id).to_owned()).collect(),
        }),
    }
}

pub(super) fn bare(n: u8, at: &str, state: HubSlotState) -> HubSlot {
    HubSlot {
        n,
        at: at.to_owned(),
        state,
    }
}

pub(super) fn daily() -> HubSlot {
    let sections = [
        "language",
        "general",
        "terminal_input",
        "theme",
        "appearance",
        "keybindings",
        "bars",
    ];
    let from = ("linux", Some(DESK));
    saved(1, "2026-12-22 21:40", Some("Daily setup"), from, &sections)
}

pub(super) fn unnamed() -> HubSlot {
    let sections = ["theme", "keybindings"];
    saved(2, "2026-12-14 08:15", None, ("macos", None), &sections)
}

pub(super) fn empty(n: u8) -> HubSlot {
    bare(n, "", HubSlotState::Empty)
}

pub(super) fn full() -> HubSlot {
    let sections: Vec<&str> = share_sections().collect();
    let from = ("linux", Some(LONG_DEVICE));
    saved(2, "2026-12-22 21:40", Some(LONG_NAME), from, &sections)
}

pub(super) fn slots() -> [HubSlot; 3] {
    [daily(), unnamed(), empty(3)]
}

pub(super) fn locked_slots() -> [HubSlot; 3] {
    [
        bare(1, "2026-12-22 21:40", HubSlotState::Locked),
        bare(2, "2026-12-14 08:15", HubSlotState::Locked),
        empty(3),
    ]
}

pub(super) fn newer_at(n: u8) -> HubSlot {
    bare(n, "2026-12-23 09:12", HubSlotState::Newer)
}

fn newer() -> HubSlot {
    newer_at(3)
}

/// 다른 기기가 다시 저장한 첫 칸.
pub(super) fn other_first() -> HubSlot {
    let sections = [
        "language",
        "general",
        "theme",
        "keybindings",
        "bars",
        "notification",
    ];
    let from = ("macos", Some("Laptop"));
    saved(1, "2026-12-23 13:58", Some("Daily setup"), from, &sections)
}

fn older() -> HubSlot {
    bare(2, "2026-12-14 08:15", HubSlotState::Older)
}

pub(super) fn damaged() -> HubSlot {
    bare(2, "2026-12-14 08:15", HubSlotState::Damaged)
}

pub(super) fn result(id: u64, n: u8, name: Option<&str>, kind: HubResultKind) -> HubResult {
    HubResult {
        id,
        slot: Some(HubResultSlot {
            n,
            name: name.map(str::to_owned),
        }),
        kind,
    }
}

pub(super) fn import_failed() -> HubResultKind {
    HubResultKind::ImportFailed(ShareImportCause::Locked {
        path: "~/.tasty/config.toml".to_owned(),
        words: DENIED.to_owned(),
    })
}

fn not_applied() -> HubResultKind {
    HubResultKind::NotApplied(vec!["Workspace categories (folders)".to_owned()])
}

/// 표본 하나의 이름, 높이, 그릴 페이지.
pub(super) type Frame<'a> = (&'a str, LogicalPx, HubPageView<'a>);

pub(super) fn frames(ui: &mut egui::Ui, theme: &Theme, frames: &[Frame<'_>]) {
    for (label, height, view) in frames {
        pair(ui, theme, label, *height, |ui, th| page(ui, th, "en", view));
    }
}

pub(super) fn popups(ui: &mut egui::Ui, theme: &Theme, popups: &[(&str, LogicalPx, HubPopup<'_>)]) {
    for (label, height, shown) in popups {
        pair(ui, theme, label, *height, |ui, th| {
            popup(ui, th, "en", *shown);
        });
    }
}

/// Spec 1: 페이지의 상태.
pub fn draw_page(ui: &mut egui::Ui, theme: &Theme) {
    let (plain, locked) = (slots(), locked_slots());
    let one_older = [daily(), older(), empty(3)];
    let one_older_empty = [daily(), unnamed(), bare(3, "", HubSlotState::Older)];
    let long = [daily(), full(), newer()];
    let list = signed_in(ALEX, listed(&plain, HubSharing::Off));
    let instead = |slots| view(signed_in(ALEX, slots));
    let record = |problem, words| view(HubBody::Record { problem, words });
    let failed = |reason| view(signed_in(NOBODY, HubSlots::Failed(reason)));
    let unsaved = |body, sign_in| HubPageView {
        record_unsaved: Some(HubRecordUnsaved {
            words: FULL_DISK,
            sign_in,
        }),
        ..view(body)
    };
    let named = |name, service| HubAccountView {
        name,
        service,
        memory_only: false,
        key_memory_only: false,
    };
    let unstored = HubAccountView {
        memory_only: true,
        ..ALEX
    };
    let no_key = |account| HubAccountView {
        key_memory_only: true,
        ..account
    };
    let told = |conflict, slots| {
        view(HubBody::SignedIn {
            account: ALEX,
            key_gone: false,
            conflict: Some(conflict),
            slots,
        })
    };
    let moved = HubConflict::default();
    let not_known = HubConflict {
        unsure: true,
        ..moved
    };
    let untouched = HubConflict {
        untouched: true,
        ..moved
    };
    let cleared = |conflict| HubConflict {
        cleared: true,
        ..conflict
    };
    let still_same = |held| HubConflict {
        same: true,
        held,
        ..not_known
    };
    let unread = HubSlots::Failed(HubReason::Unreachable);
    let out = HubBody::SignedOut(HubSignIn::Out(None));
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        frames(
            ui,
            theme,
            &[
                ("signed in", PAGE, with_device(view(list))),
                (
                    "passphrase on",
                    PAGE,
                    with_device(view(signed_in(ALEX, listed(&plain, HubSharing::On)))),
                ),
                (
                    "passphrase on, no key here",
                    PAGE,
                    view(signed_in(ALEX, listed(&locked, HubSharing::Locked))),
                ),
                ("loading", HALF, view(signed_in(NOBODY, HubSlots::Loading))),
                (
                    "loading again, the name is known",
                    HALF,
                    instead(HubSlots::Loading),
                ),
                ("unreachable", HALF, failed(HubReason::Unreachable)),
                ("server error", HALF, failed(HubReason::Server)),
                ("too many requests", HALF, failed(HubReason::Busy)),
                ("key state newer", HALF, instead(HubSlots::KeyNewer)),
                ("key state not readable", HALF, instead(HubSlots::KeyBad)),
                ("passphrase refused", HALF, instead(HubSlots::Refused)),
                ("went back", HALF, instead(HubSlots::Stale)),
                ("saved data gone", HALF, instead(HubSlots::Missing)),
                (
                    "one slot older",
                    PAGE,
                    view(signed_in(ALEX, listed(&one_older, HubSharing::On))),
                ),
                (
                    "one slot older, no time",
                    PAGE,
                    view(signed_in(ALEX, listed(&one_older_empty, HubSharing::On))),
                ),
                (
                    "changed meanwhile",
                    TALL,
                    told(moved, listed(&locked, HubSharing::Locked)),
                ),
                (
                    "changed meanwhile, cleared",
                    TALL,
                    told(cleared(moved), listed(&locked, HubSharing::Locked)),
                ),
                ("changed meanwhile, not loaded", TALL, told(moved, unread)),
                (
                    "changed meanwhile, cleared, not loaded",
                    TALL,
                    told(cleared(moved), unread),
                ),
                (
                    "passphrase changed while its popup was open",
                    TALL,
                    told(untouched, listed(&locked, HubSharing::Locked)),
                ),
                (
                    "not known whether it was made",
                    TALL,
                    told(not_known, listed(&plain, HubSharing::Off)),
                ),
                (
                    "not known, still the same",
                    TALL,
                    told(still_same(None), listed(&plain, HubSharing::Off)),
                ),
                (
                    "not known, still the same, a new key held",
                    TALL,
                    told(
                        still_same(Some(HubHeldKey::Next)),
                        listed(&plain, HubSharing::On),
                    ),
                ),
                (
                    "not known, still the same, the first key held",
                    TALL,
                    told(
                        still_same(Some(HubHeldKey::First)),
                        listed(&plain, HubSharing::Off),
                    ),
                ),
                (
                    "not known, cleared",
                    TALL,
                    told(cleared(not_known), listed(&locked, HubSharing::Locked)),
                ),
                ("not known, not loaded", TALL, told(not_known, unread)),
                (
                    "not known, not loaded, a new key held",
                    TALL,
                    told(
                        HubConflict {
                            held: Some(HubHeldKey::Next),
                            ..not_known
                        },
                        unread,
                    ),
                ),
                (
                    "not known, cleared, not loaded",
                    TALL,
                    told(cleared(not_known), unread),
                ),
                ("reading", SHORT, view(HubBody::ReadingStore(WAITED))),
                ("not read", SHORT, view(HubBody::StoreFailed(SHUT))),
                (
                    "not read, another reason",
                    SHORT,
                    view(HubBody::LoginUnread(NO_THREAD)),
                ),
                (
                    "record not opened",
                    SHORT,
                    record(HubRecordProblem::Unreadable, Some(DENIED)),
                ),
                (
                    "record damaged",
                    SHORT,
                    record(HubRecordProblem::Damaged, None),
                ),
                ("record newer", SHORT, record(HubRecordProblem::Newer, None)),
                (
                    "record deleted, the file stayed",
                    SHORT,
                    HubPageView {
                        link_left: true,
                        ..record(HubRecordProblem::Damaged, Some(DENIED))
                    },
                ),
                ("record not written", TALL, unsaved(list, false)),
                (
                    "record not written, just signed in",
                    TALL,
                    unsaved(list, true),
                ),
                (
                    "record not written, signed out",
                    HALF,
                    with_device(unsaved(out, false)),
                ),
                (
                    "the sign-in was not saved",
                    TALL,
                    view(signed_in(unstored, listed(&plain, HubSharing::Off))),
                ),
                (
                    "the slot key was not saved",
                    TALL,
                    view(signed_in(no_key(ALEX), listed(&plain, HubSharing::On))),
                ),
                (
                    "neither was saved",
                    TALL,
                    view(signed_in(no_key(unstored), listed(&plain, HubSharing::On))),
                ),
                (
                    "service not known",
                    PAGE,
                    view(signed_in(
                        named(Some("Alex Morgan"), None),
                        listed(&plain, HubSharing::Off),
                    )),
                ),
                (
                    "no name",
                    PAGE,
                    view(signed_in(
                        named(None, Some("Naver")),
                        listed(&plain, HubSharing::Off),
                    )),
                ),
                (
                    "long",
                    PAGE,
                    HubPageView {
                        device: HubDeviceView {
                            saved: LONG_DEVICE,
                            check: &same,
                        },
                        ..view(signed_in(
                            named(Some(LONG_ACCOUNT), Some("Google")),
                            listed(&long, HubSharing::Off),
                        ))
                    },
                ),
            ],
        );
        for (label, words) in [
            ("device name typed", DESK),
            (
                "device name too long",
                &format!("{LONG_DEVICE} Second floor"),
            ),
            ("device name can't be used", HIDDEN),
            ("device name with a tab first", TABBED),
        ] {
            pair(ui, theme, label, HALF, |ui, th| typed(ui, th, words));
        }
        popups(
            ui,
            theme,
            &[
                (
                    "delete the record",
                    SHORT,
                    HubPopup::DeleteRecord(HubPopupStep::Ask),
                ),
                (
                    "deleting the record",
                    SHORT,
                    HubPopup::DeleteRecord(HubPopupStep::Working(WAITED)),
                ),
                (
                    "record not deleted",
                    HALF,
                    HubPopup::DeleteRecord(HubPopupStep::Failed(KEPT)),
                ),
                (
                    "go on, still encrypted",
                    HALF,
                    HubPopup::Forget(HubForget::Encrypted),
                ),
                (
                    "go on, not encrypted",
                    HALF,
                    HubPopup::Forget(HubForget::Plain),
                ),
                (
                    "go on, saved data gone",
                    HALF,
                    HubPopup::Forget(HubForget::Nothing),
                ),
            ],
        );
    });
    let views = ["en", "ko", "ja", "zh-Hans"].map(|lang| {
        HelpView::of(lang, "settings.hub.device", "settings.hub.device_desc")
            .second("settings.hub.device_sent")
            .tall()
    });
    help_views(ui, theme, "hub_device_help", &views);

    spec::meta(
        ui,
        theme,
        &[
            ("place", "General L2, last row, under Import / Export"),
            (
                "order",
                "account \u{b7} slots \u{b7} Hub passphrase \u{b7} device name",
            ),
            (
                "loading, not loaded",
                "CenterState in the list's place \u{b7} the passphrase part is hidden, the device name stays",
            ),
        ],
        &[
            TokenChip::without_color("settings-content-max-width", "column 620"),
            TokenChip::without_color("motion-busy-delay", "waiting line after 200ms"),
        ],
    );
}

/// Spec 2: 로그인과 로그아웃.
pub fn draw_sign_in(ui: &mut egui::Ui, theme: &Theme) {
    let at = |sign_in| view(HubBody::SignedOut(sign_in));
    let ended = |end| at(HubSignIn::Out(Some(end)));
    let items = |items| HubPageView {
        items_left: Some((items, GONE)),
        ..at(HubSignIn::Out(None))
    };
    let left = |view| HubPageView {
        link_left: true,
        ..view
    };
    let plain = slots();
    let kept = HubPageView {
        sign_out_failed: Some(KEPT),
        ..view(signed_in(ALEX, listed(&plain, HubSharing::Off)))
    };
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        frames(
            ui,
            theme,
            &[
                ("signed out", SHORT, at(HubSignIn::Out(None))),
                (
                    "signed out, device name set",
                    SHORT,
                    with_device(at(HubSignIn::Out(None))),
                ),
                ("opening", SHORT, at(HubSignIn::Opening)),
                ("waiting", SHORT, at(HubSignIn::Waiting)),
                ("browser did not open", SHORT, at(HubSignIn::OpenFailed)),
                ("canceled", SHORT, ended(HubSignInEnd::Canceled)),
                ("not approved", SHORT, ended(HubSignInEnd::Denied)),
                ("timed out", SHORT, ended(HubSignInEnd::TimedOut)),
                ("not finished", SHORT, ended(HubSignInEnd::Failed)),
                ("browser not opened", SHORT, ended(HubSignInEnd::Port)),
                ("expired", SHORT, at(HubSignIn::Expired { unsure: false })),
                (
                    "expired, last change not known",
                    SHORT,
                    at(HubSignIn::Expired { unsure: true }),
                ),
                (
                    "connection may be left",
                    SHORT,
                    left(at(HubSignIn::Out(None))),
                ),
                (
                    "connection may be left, device name set",
                    HALF,
                    left(with_device(at(HubSignIn::Out(None)))),
                ),
                ("items may be left", HALF, items(HubItems::Login)),
                ("only a slot key", HALF, items(HubItems::Key)),
                ("the connection too", HALF, left(items(HubItems::Login))),
                (
                    "sign-in, record not written",
                    HALF,
                    items(HubItems::LoginUnsaved),
                ),
                (
                    "both, record not written",
                    HALF,
                    items(HubItems::BothUnsaved),
                ),
                (
                    "slot key, record not written",
                    HALF,
                    items(HubItems::KeyUnsaved),
                ),
                ("sign out failed, on the page", TALL, kept),
            ],
        );
        popups(
            ui,
            theme,
            &[
                ("sign out", SHORT, HubPopup::SignOut(HubPopupStep::Ask)),
                (
                    "signing out",
                    SHORT,
                    HubPopup::SignOut(HubPopupStep::Working(WAITED)),
                ),
                (
                    "not signed out",
                    SHORT,
                    HubPopup::SignOut(HubPopupStep::Failed(KEPT)),
                ),
            ],
        );
    });
    spec::meta(
        ui,
        theme,
        &[
            (
                "wait",
                "5 minutes, then timeout \u{b7} closing Settings cancels",
            ),
            (
                "browser did not open",
                "Copy address becomes the primary button \u{b7} Tasty keeps waiting",
            ),
        ],
        &[
            TokenChip::without_color("info-modal-width", "popup 440"),
            TokenChip::without_color("measure-md", "waiting text 400"),
        ],
    );
}

/// Spec 3: 저장 칸의 행과 결과.
pub fn draw_slots(ui: &mut egui::Ui, theme: &Theme) {
    let (plain, locked) = (slots(), locked_slots());
    let broken = [daily(), damaged(), newer()];
    let list = signed_in(ALEX, listed(&plain, HubSharing::Off));
    let busy = |clearing, getting| {
        view(signed_in(
            ALEX,
            HubSlots::List(HubSlotList {
                slots: &plain,
                sharing: HubSharing::Off,
                clearing,
                saving: &[],
                getting,
            }),
        ))
    };
    let daily_name = Some("Daily setup");
    let get_failed = || HubResultKind::GetFailed(HubReason::Server);
    let clear = [result(
        1,
        1,
        None,
        HubResultKind::ClearUnsure(HubReason::Unreachable),
    )];
    let get = [result(1, 1, daily_name, get_failed())];
    let moved = |moved| [result(1, 1, daily_name, HubResultKind::GetMoved(moved))];
    let (now_other, now_cleared) = (moved(HubMoved::Changed), moved(HubMoved::Emptied));
    let keys = moved(HubMoved::Keys { emptied: false });
    let no_key = moved(HubMoved::Same);
    let other = [other_first(), unnamed(), empty(3)];
    let cleared = [empty(1), unnamed(), empty(3)];
    let newer_first = [newer_at(1), unnamed(), empty(3)];
    let refused = [result(
        1,
        1,
        None,
        HubResultKind::ClearUnsure(HubReason::Server),
    )];
    let unapplied = [result(1, 1, daily_name, not_applied())];
    let changed = [result(
        1,
        1,
        daily_name,
        HubResultKind::ImportFailed(ShareImportCause::Changed),
    )];
    let two = [
        result(2, 2, None, get_failed()),
        result(1, 1, daily_name, import_failed()),
    ];
    let own = |id, kind| HubResult {
        id,
        slot: None,
        kind,
    };
    let signed_out = [own(2, import_failed()), own(1, not_applied())];
    let told = |results, body| HubPageView {
        results,
        ..view(body)
    };
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        frames(
            ui,
            theme,
            &[
                ("clearing", PAGE, busy(&[(1, WAITED)], None)),
                ("loading a slot", PAGE, busy(&[], Some((1, WAITED)))),
                (
                    "damaged, newer",
                    PAGE,
                    view(signed_in(ALEX, listed(&broken, HubSharing::Off))),
                ),
                (
                    "locked",
                    PAGE,
                    view(signed_in(ALEX, listed(&locked, HubSharing::Locked))),
                ),
                ("clear not confirmed", TALL, told(&clear, list)),
                (
                    "clear refused, no slot is listed",
                    HALF,
                    told(&refused, signed_in(ALEX, HubSlots::Stale)),
                ),
                ("get failed", TALL, told(&get, list)),
                (
                    "the slot had changed",
                    TALL,
                    told(&now_other, signed_in(ALEX, listed(&other, HubSharing::Off))),
                ),
                (
                    "the slot was cleared",
                    TALL,
                    told(
                        &now_cleared,
                        signed_in(ALEX, listed(&cleared, HubSharing::Off)),
                    ),
                ),
                (
                    "newer format now",
                    TALL,
                    told(
                        &now_other,
                        signed_in(ALEX, listed(&newer_first, HubSharing::Off)),
                    ),
                ),
                (
                    "the passphrase had changed",
                    TALL,
                    told(&keys, signed_in(ALEX, listed(&locked, HubSharing::Locked))),
                ),
                (
                    "no key here any more",
                    TALL,
                    told(
                        &no_key,
                        signed_in(ALEX, listed(&locked, HubSharing::Locked)),
                    ),
                ),
                ("not applied", TALL, told(&unapplied, list)),
                ("the settings here changed", TALL, told(&changed, list)),
                ("two failures", TALL, told(&two, list)),
                (
                    "signed out meanwhile",
                    HALF,
                    told(&signed_out, HubBody::SignedOut(HubSignIn::Out(None))),
                ),
            ],
        );
        popups(
            ui,
            theme,
            &[
                ("clear a slot", SHORT, HubPopup::Clear(&daily())),
                (
                    "clear a slot without a name",
                    SHORT,
                    HubPopup::Clear(&unnamed()),
                ),
                ("clear a locked slot", SHORT, HubPopup::Clear(&locked[0])),
            ],
        );
    });
    spec::meta(
        ui,
        theme,
        &[
            (
                "row",
                "space-md above and below \u{b7} separator under each \u{b7} buttons sm, space-xs apart",
            ),
            (
                "loading a slot",
                "that row's buttons off at once \u{b7} after 200ms the line takes the place of the time",
            ),
        ],
        &[
            TokenChip::without_color("separator", "row rules"),
            TokenChip::without_color("label-detail-gap", "name to time 2"),
        ],
    );
}

/// 첫 저장 칸의 섹션과 바뀔 것.
fn daily_rows() -> Vec<ShareImportRow> {
    let from = |platform: &str, at: &str| ShareSource {
        platform: platform.to_owned(),
        version: "0.14.0".to_owned(),
        at: at.to_owned(),
    };
    let HubSlotState::Saved(saved) = daily().state else {
        return Vec::new();
    };
    let file = mixed_rows();
    let row = |id: String| {
        let same =
            |row: &&ShareImportRow| row.id == id && matches!(row.kind, ShareImportKind::Ready(_));
        let one = || {
            ShareImportKind::Ready(ShareReady {
                changes: Some(1),
                ..ShareReady::default()
            })
        };
        let from = match id.as_str() {
            "general" | "theme" | "keybindings" => from("macos", "2026-12-21 09:12"),
            _ => from("linux", "2026-12-22 21:40"),
        };
        let found = file.iter().find(same);
        let mut kind = found.map_or_else(one, |row| row.kind.clone());
        // 이 플랫폼이 이 판으로 저장한 섹션에는 모든 값이 있다.
        if let ShareImportKind::Ready(ready) = &mut kind
            && from.platform == "linux"
        {
            ready.reset = 0;
        }
        ShareImportRow { id, from, kind }
    };
    saved.sections.into_iter().map(row).collect()
}

fn get(ui: &mut egui::Ui, th: &Theme, lang: &str, phase: ShareImportPhase<'_>) {
    let title = t_lang_fill(lang, "settings.hub.get_screen", None, &["1"]);
    let from = (title.as_str(), "Daily setup");
    import_from(ui, th, lang, from, &daily_rows(), phase, None);
}

/// Spec 4: 저장 칸에서 가져오는 화면과 그 앞의 질문.
pub fn draw_get(ui: &mut egui::Ui, theme: &Theme) {
    let locked = ShareImportCause::Locked {
        path: "~/.tasty/config.toml".to_owned(),
        words: DENIED.to_owned(),
    };
    let changed = ["theme".to_owned()];
    let slots = ShareUnsavedFor::Slots;
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for (label, phase) in [
            ("get", ShareImportPhase::Choose),
            (
                "the settings here had changed",
                ShareImportPhase::Updated(&changed),
            ),
            ("failed", ShareImportPhase::Failed(&locked)),
        ] {
            pair(ui, theme, label, PAGE, |ui, th| get(ui, th, "en", phase));
        }
        pair(ui, theme, "unsaved edits", SHORT, |ui, th| {
            unsaved(ui, th, "en", slots, ShareUnsavedPhase::Ask);
        });
        pair(ui, theme, "not saved", HALF, |ui, th| {
            unsaved(ui, th, "en", slots, NOT_SAVED);
        });
        pair(ui, theme, "some saved", HALF, |ui, th| {
            partly_saved(ui, th, "en", slots);
        });
    });
}

/// Spec 5: 언어마다 긴 화면.
pub fn draw_languages(ui: &mut egui::Ui, theme: &Theme) {
    let long = [daily(), older(), newer()];
    let plain = slots();
    let [(_, mocha), _] = themes(theme);
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for lang in ["en", "ko", "ja", "zh-Hans"] {
            let item = |ui: &mut egui::Ui, id: &str, height, draw: &dyn Fn(&mut egui::Ui)| {
                spec::wrap_item(ui, |ui| {
                    ui.push_id((lang, id), |ui| {
                        screen(ui, &mocha, &format!("{lang} \u{b7} {id}"), height, draw);
                    });
                });
            };
            item(ui, "rows", TALL, &|ui| {
                let body = signed_in(ALEX, listed(&long, HubSharing::On));
                page(ui, &mocha, lang, &with_device(view(body)));
            });
            item(ui, "items left", TALL, &|ui| {
                let shown = HubPageView {
                    link_left: true,
                    items_left: Some((HubItems::BothUnsaved, GONE)),
                    record_unsaved: Some(HubRecordUnsaved {
                        words: FULL_DISK,
                        sign_in: false,
                    }),
                    ..with_device(view(HubBody::SignedOut(HubSignIn::OpenFailed)))
                };
                page(ui, &mocha, lang, &shown);
            });
            item(ui, "older, no time", PAGE, &|ui| {
                let rows = [
                    bare(1, "", HubSlotState::Older),
                    unnamed(),
                    bare(3, "", HubSlotState::Older),
                ];
                let body = signed_in(ALEX, listed(&rows, HubSharing::Off));
                page(ui, &mocha, lang, &view(body));
            });
            item(ui, "neither was saved", TALL, &|ui| {
                let account = HubAccountView {
                    memory_only: true,
                    key_memory_only: true,
                    ..ALEX
                };
                let body = signed_in(account, listed(&plain, HubSharing::On));
                page(ui, &mocha, lang, &view(body));
            });
            item(ui, "login not read", SHORT, &|ui| {
                page(ui, &mocha, lang, &view(HubBody::LoginUnread(NO_THREAD)));
            });
            item(ui, "store not read", SHORT, &|ui| {
                page(ui, &mocha, lang, &view(HubBody::StoreFailed(SHUT)));
            });
            item(ui, "slots that moved", MOVED, &|ui| {
                let name = Some("Daily setup");
                let kind = |moved| HubResultKind::GetMoved(moved);
                let results = [
                    result(1, 1, name, kind(HubMoved::Changed)),
                    result(2, 2, None, kind(HubMoved::Changed)),
                    result(3, 3, None, kind(HubMoved::Emptied)),
                    result(4, 1, name, kind(HubMoved::Keys { emptied: false })),
                    result(5, 2, None, kind(HubMoved::Same)),
                ];
                let rows = [newer_at(1), damaged(), empty(3)];
                let shown = HubPageView {
                    results: &results,
                    ..view(signed_in(ALEX, listed(&rows, HubSharing::Off)))
                };
                page(ui, &mocha, lang, &shown);
            });
            item(ui, "slots that moved, locked", TALL, &|ui| {
                let kind = HubResultKind::GetMoved(HubMoved::Keys { emptied: false });
                let results = [result(1, 1, Some("Daily setup"), kind)];
                let rows = locked_slots();
                let shown = HubPageView {
                    results: &results,
                    ..view(signed_in(ALEX, listed(&rows, HubSharing::Locked)))
                };
                page(ui, &mocha, lang, &shown);
            });
            item(ui, "get", PAGE, &|ui| {
                get(ui, &mocha, lang, ShareImportPhase::Choose);
            });
            item(ui, "edits not saved", HALF, &|ui| {
                partly_saved(ui, &mocha, lang, ShareUnsavedFor::Slots);
            });
            item(ui, "forget", HALF, &|ui| {
                popup(ui, &mocha, lang, HubPopup::Forget(HubForget::Encrypted));
            });
            item(ui, "clear", SHORT, &|ui| {
                popup(ui, &mocha, lang, HubPopup::Clear(&plain[0]));
            });
            item(ui, "delete the record", HALF, &|ui| {
                popup(
                    ui,
                    &mocha,
                    lang,
                    HubPopup::DeleteRecord(HubPopupStep::Failed(KEPT)),
                );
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
        for draw in [
            draw_page,
            draw_sign_in,
            draw_slots,
            draw_get,
            draw_languages,
        ] {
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
