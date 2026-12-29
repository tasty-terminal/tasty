//! 페이지와 팝업이 받은 상태를 어떻게 보이고 무엇을 돌려주는지 본다. 문구 대신 키를 그려 어느 문구가 어디에 있는지 찾는다.

mod passphrase_tests;
mod recovery_tests;
mod save_tests;

use egui::Rect;

use super::*;
use crate::ShareImportCause;
use crate::settings::settings_share::parts::remember_keyboard;

const SIZE: egui::Vec2 = egui::vec2(700.0, 1600.0);

/// 키와 채울 값을 이은 글.
fn keys(key: &str, _: Option<u64>, args: &[&str]) -> String {
    let short = key.rsplit('.').next().unwrap_or(key);
    if args.is_empty() {
        short.to_owned()
    } else {
        format!("{short}({})", args.join("|"))
    }
}

const COPY: ShareCopy<'static> = ShareCopy {
    text: &keys,
    lang: "en",
};
const SHOWN: ShareWait = ShareWait { shown: true };
const HIDDEN: ShareWait = ShareWait { shown: false };

fn check(typed: &str) -> HubDeviceCheck {
    match typed {
        "saved" => HubDeviceCheck::Same,
        "bad" => HubDeviceCheck::BadCharacters,
        "long" => HubDeviceCheck::TooLong,
        _ => HubDeviceCheck::Ready,
    }
}

struct Window {
    ctx: egui::Context,
    size: egui::Vec2,
    texts: Vec<(String, Rect)>,
    inks: Vec<(String, egui::Color32)>,
    typed: String,
}

impl Window {
    fn new() -> Self {
        Self {
            ctx: tasty_egui_theme::new_context(),
            size: SIZE,
            texts: Vec::new(),
            inks: Vec::new(),
            typed: "saved".to_owned(),
        }
    }

    fn pass<R>(
        &mut self,
        events: Vec<egui::Event>,
        draw: &dyn Fn(&mut egui::Ui, &Theme, &mut String) -> R,
    ) -> R {
        let theme = tasty_themes::mocha_fallback();
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, self.size)),
            events,
            ..Default::default()
        };
        let mut result = None;
        let typed = &mut self.typed;
        let mut out = self.ctx.run_pass(raw, |ctx| {
            ctx.root_ui(|root| {
                egui::CentralPanel::default().show(root, |ui| {
                    result = Some(draw(ui, &theme, typed));
                })
            });
        });
        out.textures_delta.clear();
        self.texts.clear();
        self.inks.clear();
        for clipped in &out.shapes {
            collect(&clipped.shape, &mut self.texts, &mut self.inks);
        }
        result.expect("the panel was drawn")
    }

    fn page(&mut self, view: &HubPageView<'_>) -> HubPageDrawn {
        let draw = |ui: &mut egui::Ui, theme: &Theme, typed: &mut String| {
            hub_page(ui, theme, COPY, view, typed)
        };
        self.pass(Vec::new(), &draw);
        self.pass(Vec::new(), &draw)
    }

    /// `label`이 적힌 자리를 누른다. 같은 글이 여럿이면 `nth`번째다.
    fn press<R>(
        &mut self,
        label: &str,
        nth: usize,
        draw: &dyn Fn(&mut egui::Ui, &Theme, &mut String) -> R,
    ) -> R {
        self.pass(Vec::new(), draw);
        self.pass(Vec::new(), draw);
        let pos = self.rects(label)[nth].center();
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.pass(vec![egui::Event::PointerMoved(pos), button(true)], draw);
        self.pass(vec![button(false)], draw)
    }

    fn click(&mut self, label: &str, nth: usize, view: &HubPageView<'_>) -> Option<HubAction> {
        let draw = |ui: &mut egui::Ui, theme: &Theme, typed: &mut String| {
            hub_page(ui, theme, COPY, view, typed)
        };
        self.press(label, nth, &draw).action
    }

    fn rects(&self, label: &str) -> Vec<Rect> {
        let found = self.texts.iter().filter(|(text, _)| text == label);
        let rects: Vec<Rect> = found.map(|(_, rect)| *rect).collect();
        assert!(!rects.is_empty(), "{label:?} is not in {:?}", self.words());
        rects
    }

    fn words(&self) -> Vec<&str> {
        self.texts.iter().map(|(text, _)| text.as_str()).collect()
    }

    fn shows(&self, label: &str) -> bool {
        self.words().contains(&label)
    }

    fn ink(&self, label: &str) -> egui::Color32 {
        let found = self.inks.iter().find(|(text, _)| text == label);
        found.expect("the label").1
    }

    /// 이 글들이 위에서부터 이 순서로 있다.
    fn assert_order(&self, labels: &[&str]) {
        let tops: Vec<f32> = labels.iter().map(|l| self.rects(l)[0].top()).collect();
        assert!(tops.is_sorted(), "{labels:?}: {tops:?}");
    }
}

fn collect(
    shape: &egui::Shape,
    out: &mut Vec<(String, Rect)>,
    inks: &mut Vec<(String, egui::Color32)>,
) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, out, inks)),
        egui::Shape::Text(text) => {
            let own = text.galley.job.sections.first();
            let own = own.map(|section| section.format.color);
            let ink = own.filter(|ink| *ink != egui::Color32::PLACEHOLDER);
            let ink = ink.unwrap_or(text.fallback_color);
            inks.push((text.galley.text().to_owned(), ink));
            out.push((text.galley.text().to_owned(), text.visual_bounding_rect()));
        }
        _ => {}
    }
}

/// 이 톤의 알림이 제목에 쓰는 색.
fn tone_ink(tone: ShareTone) -> egui::Color32 {
    let theme = tasty_themes::mocha_fallback();
    match tone {
        ShareTone::Danger => theme.accent_danger_raised().to_egui(),
        _ => theme.accent_warning_raised().to_egui(),
    }
}

fn view(body: HubBody<'_>) -> HubPageView<'_> {
    HubPageView {
        body,
        link_left: false,
        items_left: None,
        record_unsaved: None,
        sign_out_failed: None,
        results: &[],
        device: HubDeviceView {
            saved: "",
            check: &check,
        },
        focus: &[],
        to_top: false,
    }
}

/// 알림을 모두 켠 페이지.
fn loud(body: HubBody<'_>) -> HubPageView<'_> {
    HubPageView {
        link_left: true,
        items_left: Some((HubItems::Login, "items")),
        record_unsaved: Some(HubRecordUnsaved {
            words: "disk",
            sign_in: false,
        }),
        sign_out_failed: Some("kept"),
        ..view(body)
    }
}

const ACCOUNT: HubAccountView<'static> = HubAccountView {
    name: Some("name"),
    service: Some("GitHub"),
    memory_only: false,
    key_memory_only: false,
};

fn signed_in(slots: HubSlots<'_>) -> HubBody<'_> {
    HubBody::SignedIn {
        account: ACCOUNT,
        key_gone: false,
        conflict: None,
        slots,
    }
}

const OUT: HubBody<'static> = HubBody::SignedOut(HubSignIn::Out(None));

fn slot(n: u8, state: HubSlotState) -> HubSlot {
    HubSlot {
        n,
        at: format!("time{n}"),
        state,
    }
}

fn saved(name: Option<&str>, device: Option<&str>) -> HubSlotState {
    HubSlotState::Saved(HubSlotSaved {
        name: name.map(str::to_owned),
        platform: "macos".to_owned(),
        device: device.map(str::to_owned),
        sections: vec!["theme".to_owned(), "language".to_owned()],
    })
}

fn listed(slots: &[HubSlot]) -> HubSlots<'_> {
    HubSlots::List(HubSlotList {
        slots,
        sharing: HubSharing::Off,
        clearing: &[],
        saving: &[],
        getting: None,
    })
}

#[test]
fn a_record_that_cannot_be_used_leaves_nothing_else_to_do() {
    for (problem, body, delete) in [
        (HubRecordProblem::Unreadable, "record_body", false),
        (HubRecordProblem::Newer, "record_newer_body", false),
        (HubRecordProblem::Damaged, "record_bad_body", true),
    ] {
        let words = Some("denied");
        let view = loud(HubBody::Record { problem, words });
        let mut window = Window::new();
        let drawn = window.page(&view);
        assert_eq!(drawn.shown, [HubNoticeId::LinkLeft, HubNoticeId::Record]);
        window.assert_order(&["sign_out_left_title", "record_title", body, "denied"]);
        assert_eq!(window.shows("forget"), delete);
        for other in ["sign_out_items_title", "record_unsaved_title", "sign_in"] {
            assert!(!window.shows(other), "{other}");
        }
        assert_eq!(
            window.click("try_again", 0, &view),
            Some(HubAction::ReadAgain)
        );
        if delete {
            assert_eq!(
                window.click("forget", 0, &view),
                Some(HubAction::DeleteRecord)
            );
        }
    }
}

#[test]
fn the_wait_for_the_key_store_shows_only_after_a_moment() {
    let mut window = Window::new();
    window.page(&loud(HubBody::ReadingStore(HIDDEN)));
    assert_eq!(window.words(), [""; 0]);
    let drawn = window.page(&loud(HubBody::ReadingStore(SHOWN)));
    assert!(window.shows("store_reading"));
    assert_eq!(drawn.shown, [], "no notice was drawn");
    let failed = loud(HubBody::StoreFailed("locked"));
    window.page(&failed);
    window.assert_order(&["store_title", "store_body", "locked", "try_again"]);
    assert!(!window.shows("sign_in"));
    assert_eq!(
        window.click("try_again", 0, &failed),
        Some(HubAction::ReadAgain)
    );
}

/// 기기 이름 머리글의 도움말을 가리키고 지연을 넘기면 두 문단이 모두 말풍선에 나온다.
#[test]
fn the_device_help_opens_with_both_paragraphs() {
    let mut window = Window::new();
    let mut view = view(OUT);
    view.device.saved = "saved";
    window.page(&view);
    assert!(!window.shows("device_desc") && !window.shows("device_sent"));
    let theme = tasty_themes::mocha_fallback();
    let head = window.rects("DEVICE")[0];
    let glyph = theme.help_hint_gap() + theme.icon_glyph_size_sm.scaled(0.5);
    let at = egui::pos2(head.right() + glyph.value(), head.center().y);
    window.pass(vec![egui::Event::PointerMoved(at)], &|ui, theme, typed| {
        hub_page(ui, theme, COPY, &view, typed)
    });
    window.page(&view);
    assert!(!window.shows("device_desc"), "the delay has not passed");
    // 시각을 주지 않은 패스는 1/60초씩 나아가고 `page`는 두 패스를 그린다.
    let passes = (theme.tooltip_delay().to_secs_f64() * 60.0).ceil() as usize;
    for _ in 0..passes / 2 + 2 {
        window.page(&view);
    }
    window.assert_order(&["DEVICE", "device_desc", "device_sent"]);
}

#[test]
fn the_signed_out_page_has_the_notices_over_the_sign_in() {
    let mut window = Window::new();
    let mut view = loud(OUT);
    let drawn = window.page(&view);
    assert_eq!(drawn.shown, [HubNoticeId::LinkLeft, HubNoticeId::ItemsLeft]);
    window.assert_order(&[
        "sign_out_left_title",
        "sign_out_items_title",
        "record_unsaved_title",
        "intro",
        "no_sync",
        "sign_in",
    ]);
    assert!(!window.shows("sign_out_failed"));
    assert!(!window.shows("DEVICE"), "no name is set");
    view.device.saved = "saved";
    window.page(&view);
    window.assert_order(&["sign_in", "DEVICE"]);
    assert!(
        !window.shows("device_desc") && !window.shows("device_sent"),
        "the field's description is in its help"
    );
    let closes = [
        HubAction::CloseLinkLeft,
        HubAction::CloseItemsLeft,
        HubAction::CloseRecordUnsaved,
    ];
    for (nth, action) in closes.into_iter().enumerate() {
        assert_eq!(window.click("unsure_close", nth, &view), Some(action));
    }
    assert_eq!(window.click("sign_in", 0, &view), Some(HubAction::SignIn));
}

#[test]
fn every_kind_of_left_items_has_its_own_words() {
    let mut window = Window::new();
    for (items, body) in [
        (HubItems::Login, "sign_out_items_body"),
        (HubItems::LoginUnsaved, "sign_out_items_body_unsaved"),
        (HubItems::BothUnsaved, "sign_out_items_body_both_unsaved"),
        (HubItems::Key, "sign_out_items_body_key"),
        (HubItems::KeyUnsaved, "sign_out_items_body_key_unsaved"),
    ] {
        window.page(&HubPageView {
            items_left: Some((items, "gone")),
            ..view(OUT)
        });
        window.assert_order(&["sign_out_items_title", body, "gone"]);
    }
}

#[test]
fn the_sign_in_shows_where_it_stands() {
    let mut window = Window::new();
    let at = |sign_in| view(HubBody::SignedOut(sign_in));
    for (end, line) in [
        (HubSignInEnd::Canceled, "canceled"),
        (HubSignInEnd::Denied, "denied"),
        (HubSignInEnd::TimedOut, "timeout"),
        (HubSignInEnd::Failed, "sign_failed"),
        (HubSignInEnd::Port, "port_failed"),
    ] {
        window.page(&at(HubSignIn::Out(Some(end))));
        window.assert_order(&["intro", line, "sign_in"]);
    }
    window.page(&at(HubSignIn::Opening));
    assert!(window.shows("opening") && !window.shows("sign_in"));
    let presses = [
        ("open_again", HubAction::OpenBrowserAgain),
        ("copy_address", HubAction::CopyAddress),
        ("cancel", HubAction::CancelSignIn),
    ];
    for (sign_in, failed) in [(HubSignIn::Waiting, false), (HubSignIn::OpenFailed, true)] {
        let view = at(sign_in);
        window.page(&view);
        assert_eq!(window.shows("open_failed"), failed);
        assert!(window.shows("waiting") && !window.shows("sign_in"));
        let left = |label: &str| window.rects(label)[0].left();
        assert_eq!(left("copy_address") < left("open_again"), failed);
        for (label, action) in presses.clone() {
            assert_eq!(window.click(label, 0, &view), Some(action));
        }
    }
    for (unsure, body) in [(false, "expired_desc"), (true, "expired_unsure")] {
        let view = at(HubSignIn::Expired { unsure });
        window.page(&view);
        window.assert_order(&["expired", body, "sign_in_again"]);
        let pressed = window.click("sign_in_again", 0, &view);
        assert_eq!(pressed, Some(HubAction::SignIn));
    }
}

#[test]
fn the_signed_in_page_follows_the_order_of_use() {
    let slots = [slot(1, HubSlotState::Empty)];
    let view = loud(signed_in(listed(&slots)));
    let mut window = Window::new();
    let drawn = window.page(&view);
    assert_eq!(drawn.shown, [HubNoticeId::SignOutFailed]);
    window.assert_order(&[
        "sign_out_failed",
        "record_unsaved_title",
        "ACCOUNT",
        "name",
        "signed_in_with(GitHub)",
        "SLOTS",
        "no_sync",
        "slot(1)",
        "PASSWORD",
        "DEVICE",
    ]);
    for other in ["sign_out_left_title", "sign_out_items_title", "intro"] {
        assert!(!window.shows(other), "{other}");
    }
    for (label, action) in [
        ("try_again", HubAction::SignOutAgain),
        ("sign_out", HubAction::SignOut),
        ("refresh", HubAction::Refresh),
    ] {
        assert_eq!(window.click(label, 0, &view), Some(action));
    }
    let closed = window.click("unsure_close", 0, &view);
    assert_eq!(closed, Some(HubAction::CloseSignOutFailed));
}

#[test]
fn an_account_without_a_name_or_a_known_service_is_no_error() {
    let mut window = Window::new();
    let account = HubAccountView {
        name: None,
        service: None,
        memory_only: true,
        key_memory_only: false,
    };
    window.page(&view(HubBody::SignedIn {
        account,
        key_gone: false,
        conflict: None,
        slots: HubSlots::Loading,
    }));
    window.assert_order(&["account_unnamed", "keystore", "SLOTS"]);
    assert!(!window.words().iter().any(|w| w.contains("signed_in_with")));
}

#[test]
fn what_stands_in_the_place_of_the_list_has_its_way_on() {
    let mut window = Window::new();
    for (slots, title, forget) in [
        (HubSlots::Failed(HubReason::Busy), "load_failed", false),
        (HubSlots::Refused, "refused_title", false),
        (HubSlots::Stale, "stale_title", true),
        (HubSlots::Missing, "missing_title", true),
        (HubSlots::KeyNewer, "key_newer_title", false),
        (HubSlots::KeyBad, "key_bad_title", false),
    ] {
        let view = view(signed_in(slots));
        window.page(&view);
        assert!(window.shows(title), "{title}");
        assert!(!window.shows("PASSWORD"), "{title}");
        assert!(window.shows("DEVICE"), "{title}");
        assert_eq!(window.shows("forget"), forget, "{title}");
        let again = window.click("try_again", 0, &view);
        assert_eq!(again, Some(HubAction::Refresh), "{title}");
        if forget {
            let forget = window.click("forget", 0, &view);
            assert_eq!(forget, Some(HubAction::Forget(None)), "{title}");
        }
    }
    window.page(&view(signed_in(HubSlots::Failed(HubReason::Busy))));
    assert!(window.shows("reason_busy"));
    let loading = view(signed_in(HubSlots::Loading));
    window.page(&loading);
    assert!(window.shows("loading"));
    assert_eq!(window.click("refresh", 0, &loading), None, "it is loading");
}

#[test]
fn a_row_shows_what_is_known_and_offers_what_can_be_done() {
    let cases: [(HubSlotState, &[&str], &[&str]); 7] = [
        (HubSlotState::Empty, &["empty"], &["save_here"]),
        (
            saved(Some("home"), Some("Desk")),
            &[
                "home",
                "saved_from(time1|macOS) \u{b7} Desk",
                "language, theme",
            ],
            &["save_here", "get", "clear"],
        ),
        (
            saved(None, None),
            &["untitled", "saved_from(time1|macOS)"],
            &["save_here", "get", "clear"],
        ),
        (
            HubSlotState::Locked,
            &["saved_at(time1)", "locked_desc"],
            &["pw_enter", "clear"],
        ),
        (
            HubSlotState::Newer,
            &["saved_at(time1)", "newer_desc"],
            &["save_here", "clear"],
        ),
        (
            HubSlotState::Damaged,
            &["saved_at(time1)", "damaged_desc"],
            &["save_here", "clear"],
        ),
        (HubSlotState::Older, &["slot_older(time1)"], &["forget"]),
    ];
    for (state, words, buttons) in cases {
        let slots = [slot(1, state.clone())];
        let view = view(signed_in(listed(&slots)));
        let mut window = Window::new();
        window.page(&view);
        for word in words {
            assert!(
                window.shows(word),
                "{state:?}: {word}: {:?}",
                window.words()
            );
        }
        for (label, action) in [
            ("save_here", HubAction::Save(1)),
            ("get", HubAction::Get(1)),
            (
                "pw_enter",
                HubAction::Passphrase(HubPassphraseKind::Enter, HubFocus::Unlock(1)),
            ),
            ("clear", HubAction::Clear(1)),
            ("forget", HubAction::Forget(Some(1))),
        ] {
            let offered = buttons.contains(&label);
            assert_eq!(window.shows(label), offered, "{state:?}: {label}");
            if offered {
                assert_eq!(window.click(label, 0, &view), Some(action));
            }
        }
        if state == HubSlotState::Older {
            assert!(!window.shows("saved_at(time1)"));
        }
    }
    // 받은 옛 버전이 빈 칸이면 시각이 없다.
    let slots = [HubSlot {
        at: String::new(),
        ..slot(1, HubSlotState::Older)
    }];
    let mut window = Window::new();
    window.page(&view(signed_in(listed(&slots))));
    assert!(window.shows("slot_older_no_time") && window.shows("forget"));
}

/// 로그인했는지 모르므로 저장 칸이나 로그인 버튼을 보이지 않는다.
#[test]
fn a_login_that_could_not_be_read_says_nothing_about_the_slots() {
    let view = loud(HubBody::LoginUnread("no thread"));
    let mut window = Window::new();
    window.page(&view);
    window.assert_order(&[
        "login_unread_title",
        "login_unread_body",
        "no thread",
        "try_again",
    ]);
    for other in ["load_failed", "sign_in", "SLOTS", "sign_out_items_title"] {
        assert!(!window.shows(other), "{other}");
    }
    let again = window.click("try_again", 0, &view);
    assert_eq!(again, Some(HubAction::ReadAgain));
}

/// 받는 동안 그 행의 버튼은 바로 꺼지고, 줄이 바뀌어도 아무것도 움직이지 않는다.
#[test]
fn a_slot_being_loaded_stays_where_it_was() {
    let slots = [
        slot(1, saved(Some("one"), None)),
        slot(2, saved(Some("two"), None)),
    ];
    let page = |getting| {
        view(signed_in(HubSlots::List(HubSlotList {
            slots: &slots,
            sharing: HubSharing::Off,
            clearing: &[],
            saving: &[],
            getting,
        })))
    };
    let mut window = Window::new();
    window.page(&page(None));
    let before = (window.rects("one")[0], window.rects("get"));
    let line = "saved_from(time1|macOS)";
    for wait in [HIDDEN, SHOWN] {
        let view = page(Some((1, wait)));
        window.page(&view);
        assert_eq!((window.rects("one")[0], window.rects("get")), before);
        assert_eq!(window.shows("getting"), wait.shown);
        assert_eq!(window.shows(line), !wait.shown);
        assert_eq!(window.click("get", 0, &view), None);
        assert_eq!(window.click("clear", 0, &view), None);
        assert_eq!(window.click("get", 1, &view), Some(HubAction::Get(2)));
    }
}

#[test]
fn a_slot_being_cleared_is_only_a_line() {
    let slots = [slot(1, saved(Some("one"), None))];
    let mut window = Window::new();
    for wait in [HIDDEN, SHOWN] {
        window.page(&view(signed_in(HubSlots::List(HubSlotList {
            slots: &slots,
            sharing: HubSharing::On,
            clearing: &[(1, wait)],
            saving: &[],
            getting: None,
        }))));
        assert!(window.shows("slot(1)") && window.shows("pw_on_desc"));
        assert_eq!(window.shows("clearing"), wait.shown);
        assert!(!window.shows("one") && !window.shows("get") && !window.shows("clear"));
    }
}

/// 사용자가 볼 수 있던 칸은 지금 내용의 첫 줄이 잘리지 않고 그려진 것이다.
#[test]
fn only_a_row_that_shows_what_is_there_now_counts_as_seen() {
    let slots = [
        slot(1, saved(Some("one"), None)),
        slot(2, HubSlotState::Older),
        slot(3, HubSlotState::Empty),
    ];
    let mut window = Window::new();
    let locked = [slot(1, HubSlotState::Locked), slot(2, HubSlotState::Newer)];
    assert_eq!(window.page(&view(signed_in(listed(&locked)))).rows, [2]);
    assert_eq!(window.page(&view(signed_in(listed(&slots)))).rows, [1, 3]);
    let bottom = window.rects("slot(3)")[0].bottom();
    let clearing = view(signed_in(HubSlots::List(HubSlotList {
        slots: &slots,
        sharing: HubSharing::Off,
        clearing: &[(1, SHOWN)],
        saving: &[],
        getting: None,
    })));
    assert_eq!(window.page(&clearing).rows, [3]);
    assert!(
        window
            .page(&view(signed_in(HubSlots::Stale)))
            .rows
            .is_empty()
    );
    window.size.y = bottom - 4.0;
    assert_eq!(window.page(&view(signed_in(listed(&slots)))).rows, [1]);
}

#[test]
fn a_result_names_its_slot_until_it_is_closed() {
    let kinds = [
        (
            HubResultKind::ClearUnsure(HubReason::Server),
            "slot(1) \u{b7} one",
            "clear_failed(reason_server)",
        ),
        (
            HubResultKind::GetFailed(HubReason::Unreachable),
            "get_failed",
            "get_failed_desc(reason_unreachable)",
        ),
        (
            HubResultKind::ImportFailed(ShareImportCause::Changed),
            "import_failed",
            "import_changed",
        ),
        (
            HubResultKind::NotApplied(vec!["A".to_owned(), "B".to_owned()]),
            "not_applied",
            "not_applied_desc(A, B)",
        ),
    ];
    let mut window = Window::new();
    for (at, (kind, title, body)) in kinds.into_iter().enumerate() {
        let id = at as u64 + 7;
        let with = |slot| {
            [HubResult {
                id,
                slot,
                kind: kind.clone(),
            }]
        };
        let slot = HubResultSlot {
            n: 1,
            name: Some("one".to_owned()),
        };
        let results = with(Some(slot));
        let view = HubPageView {
            results: &results,
            ..view(signed_in(HubSlots::Loading))
        };
        let drawn = window.page(&view);
        assert_eq!(drawn.shown, [HubNoticeId::Result(id)]);
        window.assert_order(&["SLOTS", title, body, "loading"]);
        assert_eq!(window.rects("slot(1) \u{b7} one").len(), 1);
        let closed = window.click("unsure_close", 0, &view);
        assert_eq!(closed, Some(HubAction::CloseResult(id)));
    }
    // 로그아웃한 뒤에는 칸을 말하지 않는다.
    let results = [HubResult {
        id: 1,
        slot: None,
        kind: HubResultKind::NotApplied(vec!["A".to_owned()]),
    }];
    window.page(&HubPageView {
        results: &results,
        ..view(OUT)
    });
    window.assert_order(&["not_applied", "intro"]);
    assert!(!window.words().iter().any(|w| w.starts_with("slot(")));
}

/// 받으려던 칸이 달라졌으면 제목은 무엇이 바뀌었는지, 본문은 그 칸의 지금 모양을 말한다. 제목에 번호가 있으면 칸 이름 줄이
/// 없다.
#[test]
fn a_slot_that_moved_says_what_changed_and_what_can_be_done_now() {
    use HubMoved::{Changed, Emptied, Keys, Same};
    let mut window = Window::new();
    let own = |state| [slot(1, state), slot(2, HubSlotState::Locked)];
    let open = own(saved(Some("theirs"), None));
    let empty = own(HubSlotState::Empty);
    let locked = own(HubSlotState::Locked);
    let newer = own(HubSlotState::Newer);
    let damaged = own(HubSlotState::Damaged);
    let older = own(HubSlotState::Older);
    let clearing = HubSlots::List(HubSlotList {
        slots: &locked,
        sharing: HubSharing::Off,
        clearing: &[(1, HIDDEN)],
        saving: &[],
        getting: None,
    });
    let check = "get_changed_desc";
    for (moved, title, tone, named) in [
        (
            Keys { emptied: false },
            "op_conflict",
            ShareTone::Warning,
            true,
        ),
        (
            Keys { emptied: true },
            "op_conflict",
            ShareTone::Warning,
            true,
        ),
        (Emptied, "emptied(1)", ShareTone::Warning, false),
        (Changed, "conflict(1)", ShareTone::Warning, false),
        (Same, "get_failed", ShareTone::Danger, true),
    ] {
        let was_empty = matches!(moved, Keys { emptied: true } | Emptied);
        for (slots, body) in [
            (listed(&open), check),
            (
                listed(&empty),
                if was_empty { "get_emptied_desc" } else { check },
            ),
            (listed(&locked), "get_failed_desc(locked_desc)"),
            (listed(&newer), "get_failed_desc(newer_desc)"),
            (listed(&damaged), "get_failed_desc(damaged_desc)"),
            (listed(&older), check),
            (clearing, check),
            (HubSlots::Loading, check),
            (HubSlots::Stale, check),
        ] {
            let results = [HubResult {
                id: 3,
                slot: Some(HubResultSlot {
                    n: 1,
                    name: Some("one".to_owned()),
                }),
                kind: HubResultKind::GetMoved(moved),
            }];
            let view = HubPageView {
                results: &results,
                ..view(signed_in(slots))
            };
            assert_eq!(window.page(&view).shown, [HubNoticeId::Result(3)]);
            window.assert_order(&["SLOTS", title, body]);
            let line = "slot(1) \u{b7} one";
            assert_eq!(window.shows(line), named, "{moved:?} {slots:?}");
            let ink = tone_ink(tone);
            assert_eq!(window.ink(title), ink, "{moved:?}");
            let closed = window.click("unsure_close", 0, &view);
            assert_eq!(closed, Some(HubAction::CloseResult(3)));
        }
    }
}

/// 목록이 보이지 않거나 어느 칸이든 비우는 중이면 문구가 최신 상태를 보인다고 하지 않는다.
#[test]
fn the_words_of_a_conflict_follow_what_the_page_shows() {
    let slots = [slot(1, HubSlotState::Empty)];
    let clearing = HubSlots::List(HubSlotList {
        slots: &slots,
        sharing: HubSharing::Off,
        clearing: &[(2, HIDDEN)],
        saving: &[],
        getting: None,
    });
    let mut window = Window::new();
    for (unsure, slots, body) in [
        (false, clearing, "op_conflict_unread"),
        (true, clearing, "op_conflict_unsure_unread"),
        (false, listed(&slots), "op_conflict_desc"),
        (false, HubSlots::Loading, "op_conflict_unread"),
        (true, listed(&slots), "op_conflict_unsure"),
        (true, HubSlots::Stale, "op_conflict_unsure_unread"),
    ] {
        window.page(&view(HubBody::SignedIn {
            account: ACCOUNT,
            key_gone: false,
            conflict: Some(HubConflict {
                unsure,
                ..HubConflict::default()
            }),
            slots,
        }));
        window.assert_order(&["no_sync", "op_conflict", body]);
    }
}

/// 아무것도 하지 않은 사이에 달라졌으면 제목만 있다. 목록이 보이지 않아도 같다.
#[test]
fn a_conflict_without_any_work_has_its_title_alone() {
    let slots = [slot(1, HubSlotState::Empty)];
    let mut window = Window::new();
    for slots in [listed(&slots), HubSlots::Loading] {
        for untouched in [true, false] {
            window.page(&view(HubBody::SignedIn {
                account: ACCOUNT,
                key_gone: false,
                conflict: Some(HubConflict {
                    untouched,
                    ..HubConflict::default()
                }),
                slots,
            }));
            assert!(window.shows("op_conflict"));
            let words = window.words();
            let told = words.iter().any(|word| word.starts_with("op_conflict_"));
            assert_eq!(told, !untouched);
        }
    }
}

#[test]
fn a_device_name_is_set_only_when_it_can_be_used() {
    let view = view(signed_in(HubSlots::Loading));
    let mut window = Window::new();
    for (typed, problem) in [
        ("saved", None),
        ("bad", Some("device_bad_chars")),
        ("long", Some("device_too_long")),
    ] {
        window.typed = typed.to_owned();
        window.page(&view);
        for key in ["device_bad_chars", "device_too_long"] {
            assert_eq!(window.shows(key), problem == Some(key), "{typed}: {key}");
        }
        assert_eq!(window.click("device_set", 0, &view), None, "{typed}");
    }
    window.typed = "new".to_owned();
    let set = window.click("device_set", 0, &view);
    assert_eq!(set, Some(HubAction::SetDevice));
}

/// Enter는 IME가 아니라 칸이 받았을 때만, 쓸 수 있는 이름에서만 정한다.
#[test]
fn enter_sets_the_device_name() {
    let view = view(signed_in(HubSlots::Loading));
    for (typed, action) in [("new", Some(HubAction::SetDevice)), ("bad", None)] {
        let mut window = Window::new();
        window.typed = typed.to_owned();
        assert_eq!(window.click(typed, 0, &view), None);
        let draw = |ui: &mut egui::Ui, theme: &Theme, typed: &mut String| {
            hub_page(ui, theme, COPY, &view, typed)
        };
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        assert_eq!(window.pass(vec![enter], &draw).action, action, "{typed}");
    }
}

fn popup_words(popup: HubPopup<'_>) -> Window {
    let mut window = Window::new();
    let draw =
        |ui: &mut egui::Ui, theme: &Theme, _: &mut String| hub_popup(ui, theme, COPY, popup, false);
    window.pass(Vec::new(), &draw);
    window.pass(Vec::new(), &draw);
    window
}

fn popup_press(popup: HubPopup<'_>, label: &str) -> Option<HubPopupPress> {
    let draw =
        |ui: &mut egui::Ui, theme: &Theme, _: &mut String| hub_popup(ui, theme, COPY, popup, false);
    // 제목과 확인 버튼의 글이 같을 수 있어 마지막 것을 누른다.
    let mut window = popup_words(popup);
    let last = window.rects(label).len() - 1;
    window.press(label, last, &draw)
}

#[test]
fn the_popups_that_end_the_sign_in_stay_until_it_is_done() {
    type Popup = fn(HubPopupStep<'static>) -> HubPopup<'static>;
    let cases: [(Popup, &str, &str); 2] = [
        (
            HubPopup::SignOut,
            "sign_out_confirm",
            "sign_out_failed_body",
        ),
        (
            HubPopup::DeleteRecord,
            "record_delete_ok",
            "record_delete_failed",
        ),
    ];
    for (popup, confirm, failed) in cases {
        let ask = popup(HubPopupStep::Ask);
        assert_eq!(popup_press(ask, confirm), Some(HubPopupPress::Confirm));
        assert_eq!(popup_press(ask, "cancel"), Some(HubPopupPress::Cancel));
        for wait in [HIDDEN, SHOWN] {
            let working = popup(HubPopupStep::Working(wait));
            assert_eq!(popup_words(working).shows("signing_out"), wait.shown);
            assert_eq!(popup_press(working, confirm), None);
            assert_eq!(popup_press(working, "cancel"), None);
        }
        let end = popup(HubPopupStep::Failed("locked"));
        let window = popup_words(end);
        window.assert_order(&["sign_out_failed", failed, "locked", "try_again"]);
        assert!(!window.shows(confirm));
        assert_eq!(popup_press(end, "try_again"), Some(HubPopupPress::Confirm));
    }
}

/// 지우거나 비우는 질문은 Enter로 바로 되지 않게 취소에서 시작한다.
#[test]
fn a_question_that_deletes_starts_on_cancel() {
    let filled = slot(1, saved(Some("one"), None));
    let cases = [
        (HubPopup::SignOut(HubPopupStep::Ask), "sign_out_confirm"),
        (HubPopup::DeleteRecord(HubPopupStep::Ask), "cancel"),
        (HubPopup::Clear(&filled), "cancel"),
        (HubPopup::Forget(HubForget::Plain), "cancel"),
    ];
    for (popup, label) in cases {
        let mut window = Window::new();
        let draw = |ui: &mut egui::Ui, theme: &Theme, _: &mut String| {
            hub_popup(ui, theme, COPY, popup, true);
            ui.memory(|m| m.focused())
        };
        window.pass(Vec::new(), &draw);
        let focused = window.pass(Vec::new(), &draw).expect("a focused button");
        let rect = window.ctx.read_response(focused).expect("a widget").rect;
        let text = window.rects(label)[0].center();
        assert!(rect.contains(text), "{label}: {rect:?} {text:?}");
    }
}

#[test]
fn clearing_asks_with_what_is_known_of_the_slot() {
    let known = slot(1, saved(Some("one"), Some("Desk")));
    let window = popup_words(HubPopup::Clear(&known));
    window.assert_order(&[
        "clear_title(1)",
        "clear_body",
        "one",
        "saved_from(time1|macOS) \u{b7} Desk",
        "language, theme",
        "clear_confirm",
    ]);
    let locked = slot(2, HubSlotState::Locked);
    let window = popup_words(HubPopup::Clear(&locked));
    window.assert_order(&["clear_body clear_unknown", "saved_at(time2)"]);
    let press = popup_press(HubPopup::Clear(&locked), "clear_confirm");
    assert_eq!(press, Some(HubPopupPress::Confirm));
}

#[test]
fn going_on_names_what_will_be_taken() {
    let all: [&str; 5] = [
        "forget_risk_settings",
        "forget_risk_pass",
        "forget_risk_plain",
        "forget_now_plain",
        "forget_now_none",
    ];
    for (now, body, shown, after) in [
        (
            HubForget::Encrypted,
            "forget_body",
            &all[..3],
            "forget_after forget_after_pass",
        ),
        (
            HubForget::Plain,
            "forget_body",
            &["forget_risk_settings", "forget_now_plain"][..],
            "forget_after",
        ),
        (
            HubForget::Nothing,
            "forget_body_none",
            &["forget_now_none"][..],
            "forget_after",
        ),
    ] {
        let window = popup_words(HubPopup::Forget(now));
        window.assert_order(&["forget_title", body, shown[0], after, "forget_ok"]);
        for key in all {
            assert_eq!(window.shows(key), shown.contains(&key), "{now:?}: {key}");
        }
    }
}

/// 잰 높이는 실제로 그린 높이와 같다.
#[test]
fn the_measured_height_of_a_popup_is_what_it_takes() {
    let draw = |ui: &mut egui::Ui, theme: &Theme, _: &mut String| {
        let popup = HubPopup::Forget(HubForget::Encrypted);
        let width = theme.field_width_xl.value();
        let measured = hub_popup_height(ui, theme, COPY, popup, width);
        let drawn = ui.vertical(|ui| {
            ui.set_max_width(width);
            hub_popup(ui, theme, COPY, popup, false);
        });
        // 마지막 버튼이 오른쪽 여백을 넘지 않는다.
        assert!((drawn.response.rect.width() - width).abs() < 1.0);
        (measured, drawn.response.rect.height())
    };
    let mut window = Window::new();
    window.pass(Vec::new(), &draw);
    let (measured, taken) = window.pass(Vec::new(), &draw);
    assert!(measured > 200.0, "{measured}");
    assert!((measured - taken).abs() < 1.0, "{measured} {taken}");
}

/// 없어진 버튼으로 가려던 포커스는 새로 고침이, 로그아웃된 페이지에서는 로그인이 받는다. 키보드로 누르지 않았으면 옮기지 않는다.
#[test]
fn the_focus_goes_to_a_button_that_is_there() {
    let slots = [
        slot(1, saved(Some("one"), None)),
        slot(2, HubSlotState::Empty),
        slot(3, HubSlotState::Older),
    ];
    let list = signed_in(listed(&slots));
    let clearing = signed_in(HubSlots::List(HubSlotList {
        slots: &slots,
        sharing: HubSharing::Off,
        clearing: &[(1, HIDDEN)],
        saving: &[],
        getting: None,
    }));
    let stale = signed_in(HubSlots::Stale);
    let damaged = HubBody::Record {
        problem: HubRecordProblem::Damaged,
        words: None,
    };
    let getting = signed_in(HubSlots::List(HubSlotList {
        slots: &slots,
        sharing: HubSharing::Off,
        clearing: &[],
        saving: &[],
        getting: Some((1, HIDDEN)),
    }));
    let failed = signed_in(HubSlots::Failed(HubReason::Busy));
    let store = HubBody::StoreFailed("locked");
    let unread = HubBody::LoginUnread("no home");
    // 비우기나 기록 지우기를 확인한 뒤의 차례.
    let after = |n| [HubFocus::Clear(n), HubFocus::Row(n), HubFocus::Again];
    for (body, focus, label) in [
        (list, &[HubFocus::Clear(1)][..], "clear"),
        (list, &[HubFocus::Get(1)], "get"),
        (list, &[HubFocus::Clear(2)], "refresh"),
        (list, &[HubFocus::Refresh], "refresh"),
        (list, &[HubFocus::SignOut], "sign_out"),
        (list, &[HubFocus::Forget(Some(3))], "forget"),
        (list, &[HubFocus::Forget(Some(1))], "refresh"),
        (list, &[HubFocus::Forget(None)], "refresh"),
        (clearing, &[HubFocus::Clear(1)], "refresh"),
        (stale, &[HubFocus::Forget(None)], "forget"),
        (stale, &[HubFocus::Forget(Some(3))], "refresh"),
        (stale, &[HubFocus::Clear(1)], "refresh"),
        (damaged, &[HubFocus::DeleteRecord], "forget"),
        (OUT, &[HubFocus::SignOut], "sign_in"),
        (OUT, &[HubFocus::DeleteRecord], "sign_in"),
        (OUT, &[HubFocus::Clear(1)], "sign_in"),
        (list, &after(1), "clear"),
        (list, &after(2), "save_here"),
        (list, &[HubFocus::Save(1)], "save_here"),
        (list, &[HubFocus::Save(3)], "refresh"),
        (list, &after(3), "forget"),
        (
            list,
            &[HubFocus::Forget(Some(1)), HubFocus::Row(1)],
            "save_here",
        ),
        (getting, &after(1), "refresh"),
        (stale, &after(1), "try_again"),
        (failed, &after(1), "try_again"),
        (store, &after(1), "try_again"),
        (unread, &after(1), "try_again"),
        (OUT, &after(1), "sign_in"),
    ] {
        for keyboard in [true, false] {
            let mut window = Window::new();
            let view = HubPageView {
                focus,
                ..view(body)
            };
            window.page(&view);
            window.ctx.memory_mut(|m| m.stop_text_input());
            remember_keyboard(&window.ctx, SharePage::Hub, keyboard);
            let draw = |ui: &mut egui::Ui, theme: &Theme, typed: &mut String| {
                hub_page(ui, theme, COPY, &view, typed);
                ui.memory(|m| m.focused())
            };
            window.pass(Vec::new(), &draw);
            let focused = window.pass(Vec::new(), &draw);
            assert_eq!(focused.is_some(), keyboard, "{focus:?}");
            if let Some(id) = focused {
                let rect = window.ctx.read_response(id).expect("a widget").rect;
                let on = |rect: &Rect, text: &str| {
                    window
                        .rects(text)
                        .iter()
                        .any(|own| rect.contains(own.center()))
                };
                assert!(on(&rect, label), "{focus:?}: {rect:?}");
                if label == "save_here" {
                    // 같은 버튼이 여러 행에 있다.
                    let n = if focus[0] == HubFocus::Clear(2) { 2 } else { 1 };
                    let own = window.rects(&format!("slot({n})"))[0];
                    let gap = (own.center().y - rect.center().y).abs();
                    assert!(gap < rect.height(), "{focus:?}: {rect:?} {own:?}");
                }
            }
        }
    }
}

/// 팝업을 키보드로 닫았는지는 닫은 버튼이 정한다. 포커스를 가진 버튼을 마우스로 눌러도 마우스다.
#[test]
fn the_button_that_closed_a_popup_tells_whether_a_key_was_used() {
    let draw = |ui: &mut egui::Ui, theme: &Theme, _: &mut String| {
        let popup = HubPopup::SignOut(HubPopupStep::Ask);
        let pressed = hub_popup(ui, theme, COPY, popup, true);
        (pressed, take_keyboard(ui, SharePage::Hub))
    };
    let enter = |pressed| egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let mut window = Window::new();
    window.pass(Vec::new(), &draw);
    window.pass(Vec::new(), &draw);
    let by_key = window.pass(vec![enter(true), enter(false)], &draw);
    assert_eq!(by_key, (Some(HubPopupPress::Confirm), true));
    for (label, press) in [
        ("sign_out_confirm", HubPopupPress::Confirm),
        ("cancel", HubPopupPress::Cancel),
    ] {
        remember_keyboard(&window.ctx, SharePage::Hub, true);
        let by_mouse = window.press(label, 0, &|ui, theme, _| {
            let popup = HubPopup::SignOut(HubPopupStep::Ask);
            let pressed = hub_popup(ui, theme, COPY, popup, true);
            let keyboard = pressed.is_some() && take_keyboard(ui, SharePage::Hub);
            (pressed, keyboard)
        });
        assert_eq!(by_mouse, (Some(press), false), "{label}");
    }
}

/// 이름은 로그에 남길 수 있는 글에 나오지 않는다. 있는지는 나온다.
#[test]
fn names_stay_out_of_debug() {
    const HIDDEN_NAME: &str = "NAME-WIDGET-19";
    let slots = [slot(1, saved(Some(HIDDEN_NAME), Some(HIDDEN_NAME)))];
    let account = HubAccountView {
        name: Some(HIDDEN_NAME),
        ..ACCOUNT
    };
    let body = HubBody::SignedIn {
        account,
        key_gone: false,
        conflict: None,
        slots: listed(&slots),
    };
    let result = HubResult {
        id: 1,
        slot: Some(HubResultSlot {
            n: 1,
            name: Some(HIDDEN_NAME.to_owned()),
        }),
        kind: HubResultKind::GetFailed(HubReason::Busy),
    };
    let theme = crate::ShareTheme {
        name: HIDDEN_NAME.to_owned(),
        is_new: true,
        clears_edits: false,
    };
    for (shown, harmless) in [
        (format!("{body:?}"), "GitHub"),
        (format!("{:?}", HubPopup::Clear(&slots[0])), "macos"),
        (format!("{result:?}"), "GetFailed"),
        (format!("{theme:?}"), "is_new: true"),
    ] {
        assert!(shown.contains(harmless) && shown.contains(".."), "{shown}");
        assert!(!shown.contains(HIDDEN_NAME), "{shown}");
    }
}

/// 보내지 않은 비우기는 까닭 없이 이번 시도가 바꾼 것이 없다고만 한다. 앞의 변경이 되었는지 모르면 그 말도 하지 않는다.
#[test]
fn a_clear_that_was_not_sent_says_only_what_is_known() {
    let slots = [slot(1, saved(None, None))];
    for (unsure, body) in [
        (false, "clear_failed(op_failed_desc())"),
        (true, "clear_failed()"),
    ] {
        let results = [HubResult {
            id: 4,
            slot: Some(HubResultSlot { n: 1, name: None }),
            kind: HubResultKind::ClearNotSent { unsure },
        }];
        let view = HubPageView {
            results: &results,
            ..view(signed_in(listed(&slots)))
        };
        let mut window = Window::new();
        assert_eq!(window.page(&view).shown, [HubNoticeId::Result(4)]);
        window.assert_order(&["slot(1)", body]);
        assert_eq!(window.ink("slot(1)"), tone_ink(ShareTone::Danger));
    }
    // 빈 까닭의 자리에 빈칸을 남기지 않는다.
    let words = |key: &str, _: Option<u64>, args: &[&str]| match key {
        "settings.hub.clear_failed" => format!("Not cleared. {}", args[0]),
        _ => format!("{} Nothing changed.", args[0]),
    };
    let copy = ShareCopy {
        text: &words,
        lang: "en",
    };
    assert_eq!(
        hub_clear_not_sent(copy, false),
        "Not cleared. Nothing changed."
    );
    assert_eq!(hub_clear_not_sent(copy, true), "Not cleared.");
}

/// 아래에 있던 페이지를 맨 위로 올린다.
#[test]
fn the_page_can_be_shown_from_its_top() {
    let slots = [slot(1, saved(None, None))];
    let mut window = Window::new();
    window.size.y = 300.0;
    let page = |to_top| HubPageView {
        record_unsaved: Some(HubRecordUnsaved {
            words: "read-only",
            sign_in: false,
        }),
        to_top,
        ..view(signed_in(listed(&slots)))
    };
    window.page(&page(false));
    let top = window.rects("record_unsaved_title")[0].top();
    let draw = |ui: &mut egui::Ui, theme: &Theme, typed: &mut String| {
        hub_page(ui, theme, COPY, &page(false), typed)
    };
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Page,
        delta: egui::vec2(0.0, -2.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: egui::Modifiers::NONE,
    };
    let over = egui::Event::PointerMoved(egui::pos2(300.0, 150.0));
    window.pass(vec![over, wheel], &draw);
    for _ in 0..60 {
        window.pass(Vec::new(), &draw);
    }
    let up = window
        .texts
        .iter()
        .find(|(text, _)| text == "record_unsaved_title");
    assert!(up.is_none_or(|(_, rect)| rect.top() < top - 50.0));
    window.page(&page(true));
    assert_eq!(window.rects("record_unsaved_title")[0].top(), top);
}
