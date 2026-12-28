//! Layouts › Bars and widgets › `notifications-popup-from-a-top-or-bottom-bar`. 정본 `layouts/bars.jsx`의
//! `NotificationsFromBarSpec`(Stage와 View `notifications-from-bar-keep-in-room`·`notifications-from-bar-with-sidebar`·
//! `notifications-from-bar-over-status`·`notifications-from-keys-no-summary`)과 `NotifLayer`를 옮긴다.
//!
//! 창은 `main-window-bars-on-four-edges`의 메인 창 표본(`main_window_with`)이고, 정본 `NOTIF_BARS`처럼 알림 위젯을
//! 상단바나 하단바로 옮겨 요약을 열린 모양으로 그린다. 팝업 자리는 본체와 같은 `tasty_sidebar::place_notifications`
//! (요약에서 연 팝업)나 `place_notifications_from_keys`(요약이 보이지 않을 때 키로 연 팝업)로 놓은 뒤
//! `keep_in_room`으로 창 안에 둔다. 요약 사각형은 `draw_bar_view`가 돌려준 `BarDrawResult.notifications`, 간격은
//! `space-xs`, 팝업 크기는 알림 팝업 폭·높이 토큰이다. 팝업 안쪽은 알림 팝업 표본(`notification_panel.rs`)이다.

use tasty_bay_layout::BaySide;
use tasty_sidebar::{
    BayWidget, SidebarScope, keep_in_room, place_notifications, place_notifications_from_keys,
};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

use crate::catalog::components::chrome::notification_panel;
use crate::catalog::layouts_bars_band::{
    self as band, Band, COUNTS, Column, NONE_UNREAD, Slot, view,
};
use crate::catalog::layouts_bars_window::{
    Bars, Edge, MainWindow, SIDES_OWN, WindowRects, main_window_with, paint_bar, paint_side_column,
};
use crate::catalog::popup_frame::{self, TitleButtons};
use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::i18n::t;

/// 정본 Stage와 View의 `MainWindow` 640 × 480.
const FRAME_W: LogicalPx = LogicalPx(640.0);
const FRAME_H: LogicalPx = LogicalPx(480.0);
/// 정본 View `notifications-from-bar-keep-in-room`의 창 폭 800(높이는 480).
const END_W: LogicalPx = LogicalPx(800.0);

/// 정본 `NotifLayer`의 `mode`: 어느 바의 요약에서 열었는지, 또는 요약 없이 키로 열었는지.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    /// 상단바의 요약에서 연다.
    Top,
    /// 하단바의 요약에서 연다.
    Bottom,
    /// 어느 바도 요약을 보이지 않을 때 키·팔레트로 연다.
    Keys,
}

/// 알림 팝업을 띄운 메인 창 표본 하나의 입력.
pub(crate) struct NotifWindow {
    pub(crate) bars: Bars,
    pub(crate) size: egui::Vec2,
    pub(crate) mode: Mode,
    /// 상단바에서 요약을 도구 모음 뒤(바 끝)에 둔다. 정본 `NOTIF_BARS.topEnd`.
    pub(crate) summary_at_end: bool,
    /// 바마다 다른 `SidebarScope`(왼쪽·오른쪽·위·아래).
    pub(crate) scopes: [&'static str; 4],
}

/// 그린 창, 요약, 팝업의 사각형. 시험만 읽는다.
#[cfg_attr(not(test), allow(dead_code))] // 이유: 그린 사각형은 시험만 읽고 표본 그리기는 버린다
#[derive(Debug, Clone, Copy)]
pub(crate) struct NotifRects {
    pub(crate) window: WindowRects,
    /// 이번 패스에 그린 알림 요약. 요약이 보이지 않으면 `None`이다.
    pub(crate) summary: Option<egui::Rect>,
    /// 팝업 사각형. 요약에서 여는데 요약이 보이지 않으면 `None`이다.
    pub(crate) popup: Option<egui::Rect>,
}

macro_rules! scopes {
    ($name:literal) => {
        [
            concat!("gallery.bars.notify.", $name, ".left"),
            concat!("gallery.bars.notify.", $name, ".right"),
            concat!("gallery.bars.notify.", $name, ".top"),
            concat!("gallery.bars.notify.", $name, ".bottom"),
        ]
    };
}

/// 정본 `NOTIF_BARS`의 바 하나를 그린다. 상·하 바는 로고·알림(열린 요약)·도구 모음(기본 세 항목과 Collapse)이고,
/// `summary_at_end`면 상단바의 요약이 도구 모음 뒤에 온다. 왼쪽 사이드바는 워크스페이스와 도구 모음이다(알림 위젯이
/// 바로 옮겨 갔다). 그린 요약 사각형을 `summary`에 적는다.
fn paint_notif_bar(
    ui: &mut egui::Ui,
    th: &Theme,
    side: BaySide,
    rect: egui::Rect,
    scope: &'static str,
    summary_at_end: bool,
    summary: &mut Option<egui::Rect>,
) {
    let [tools, plugins, accounts, settings] = band::default_toolbar(0);
    let items = [tools, plugins, accounts, settings, band::collapse(side)];
    match side {
        BaySide::Left => {
            let none = band::summary(NONE_UNREAD, false, false);
            paint_side_column(
                ui,
                th,
                rect,
                &Column {
                    scope: SidebarScope(scope),
                    side,
                    width: LogicalPx(rect.width()),
                    widgets: &[BayWidget::Workspaces, BayWidget::Toolbar],
                    summary: &none,
                    lengths: &[],
                    items: Some(&items),
                    plugin_alert: 0,
                    tools_open: false,
                },
            );
        }
        BaySide::Top | BaySide::Bottom => {
            let open = band::summary(COUNTS, false, true);
            let slots = if side == BaySide::Top && summary_at_end {
                [Slot::logo(), Slot::toolbar(&items), Slot::notifications()]
            } else {
                [Slot::logo(), Slot::notifications(), Slot::toolbar(&items)]
            };
            let result = band::paint_band(
                ui,
                th,
                rect,
                &Band {
                    scope: SidebarScope(scope),
                    bar: if side == BaySide::Top {
                        "top"
                    } else {
                        "bottom"
                    },
                    side,
                    slots: &slots,
                    summary: &open,
                    open_tools: None,
                },
            );
            if result.notifications.is_some() {
                *summary = result.notifications;
            }
        }
        BaySide::Right => paint_bar(ui, th, side, rect, scope),
    }
}

/// 정본 `MainWindow`와 `NotifLayer`: 메인 창을 그리고 알림 팝업을 키트가 두는 자리에 그린다.
pub(crate) fn notif_window(ui: &mut egui::Ui, th: &Theme, win: &NotifWindow) -> NotifRects {
    let mut summary = None;
    let window = main_window_with(
        ui,
        th,
        &MainWindow {
            bars: win.bars,
            corners: SIDES_OWN,
            step: "narrow",
            size: win.size,
            title_bar: false,
            scopes: win.scopes,
        },
        |ui, th, side, rect, scope| {
            paint_notif_bar(ui, th, side, rect, scope, win.summary_at_end, &mut summary);
        },
    );
    let size = egui::vec2(
        th.notifications_popup_width().value(),
        th.notifications_popup_height().value(),
    );
    let gap = th.spacing_xs.value();
    let at = match win.mode {
        Mode::Top => summary.map(|s| place_notifications(BaySide::Top, s, size, gap)),
        Mode::Bottom => summary.map(|s| place_notifications(BaySide::Bottom, s, size, gap)),
        Mode::Keys => Some(place_notifications_from_keys(
            window.work.left(),
            window.status.top(),
            size,
            gap,
        )),
    };
    // room은 타이틀바 아래의 창 안쪽이다(정본 `keepInRoom`의 room).
    let popup = at.map(|at| keep_in_room(at, size, window.bounds));
    if let Some(popup) = popup {
        // 정본 `shadow-popover`(앵커에 붙은 팝업, scrim 없음). 그림자는 창 경계에서, 본문은 팝업 경계에서 자른다.
        let shadow_clip = window.bounds.intersect(ui.clip_rect());
        ui.painter().with_clip_rect(shadow_clip).add(
            th.shadow_popover()
                .to_egui()
                .as_shape(popup, th.corner_radius.value()),
        );
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("gallery.bars.notify.popup", win.scopes[0]))
                .max_rect(popup)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        child.set_clip_rect(popup.intersect(window.bounds).intersect(ui.clip_rect()));
        popup_frame::draw_panel_with_shadow(
            &mut child,
            th,
            t("notification_panel.window_title"),
            LogicalPx(popup.width()),
            LogicalPx(popup.height()),
            TitleButtons::FULLSCREEN_AND_CLOSE,
            None,
            |ui| notification_panel::content(ui, th, false, false),
        );
    }
    NotifRects {
        window,
        summary,
        popup,
    }
}

/// 캡션과 알림 팝업을 띄운 메인 창 하나.
fn labelled(ui: &mut egui::Ui, th: &Theme, label: &str, win: &NotifWindow) {
    spec::cluster(ui, th, label, |ui| {
        notif_window(ui, th, win);
    });
}

const TOP: Bars = Bars {
    left: Edge::Off,
    right: Edge::Off,
    top: Edge::Open,
    bottom: Edge::Off,
};

const BOTTOM: Bars = Bars {
    left: Edge::Off,
    right: Edge::Off,
    top: Edge::Off,
    bottom: Edge::Open,
};

fn frame_size() -> egui::Vec2 {
    egui::vec2(FRAME_W.value(), FRAME_H.value())
}

/// 정본 Stage의 두 창(상단바에서 요약 아래로, 하단바에서 요약 위로)과 캡션.
pub(crate) fn stage_windows() -> [(&'static str, NotifWindow); 2] {
    [
        (
            "top bar · below the summary, left-aligned, space-xs under it",
            NotifWindow {
                bars: TOP,
                size: frame_size(),
                mode: Mode::Top,
                summary_at_end: false,
                scopes: scopes!("stage_top"),
            },
        ),
        (
            "bottom bar · above the summary, left-aligned, space-xs over it, over the status bar",
            NotifWindow {
                bars: BOTTOM,
                size: frame_size(),
                mode: Mode::Bottom,
                summary_at_end: false,
                scopes: scopes!("stage_bottom"),
            },
        ),
    ]
}

/// 정본 View `notifications-from-bar-keep-in-room`의 창: 폭 800, 요약이 상단바 끝.
pub(crate) fn keep_in_room_window() -> NotifWindow {
    NotifWindow {
        bars: TOP,
        size: egui::vec2(END_W.value(), FRAME_H.value()),
        mode: Mode::Top,
        summary_at_end: true,
        scopes: scopes!("keep_in_room"),
    }
}

/// 정본 View `notifications-from-keys-no-summary`의 창: 왼쪽 사이드바, 상단바는 접혀 탭만 남는다.
pub(crate) fn keys_window() -> NotifWindow {
    NotifWindow {
        bars: Bars {
            left: Edge::Open,
            top: Edge::Collapsed,
            ..Bars::default()
        },
        size: frame_size(),
        mode: Mode::Keys,
        summary_at_end: false,
        scopes: scopes!("keys"),
    }
}

fn with_sidebar(ui: &mut egui::Ui, th: &Theme) {
    labelled(
        ui,
        th,
        "left sidebar and top bar · from the top bar's summary",
        &NotifWindow {
            bars: Bars {
                left: Edge::Open,
                top: Edge::Open,
                ..Bars::default()
            },
            size: frame_size(),
            mode: Mode::Top,
            summary_at_end: false,
            scopes: scopes!("sidebar_top"),
        },
    );
    labelled(
        ui,
        th,
        "left sidebar and bottom bar · from the bottom bar's summary",
        &NotifWindow {
            bars: Bars {
                left: Edge::Open,
                bottom: Edge::Open,
                ..Bars::default()
            },
            size: frame_size(),
            mode: Mode::Bottom,
            summary_at_end: false,
            scopes: scopes!("sidebar_bottom"),
        },
    );
}

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for (label, win) in stage_windows() {
            labelled(ui, theme, label, &win);
        }
    });
    view(
        ui,
        theme,
        "notifications-from-bar-keep-in-room · a summary near the window's right end: placed below it, then moved left until the popup fits (keepInRoom)",
        |ui| {
            labelled(
                ui,
                theme,
                "800 window · the summary after the toolbar · the popup moved left, its right edge on the window's",
                &keep_in_room_window(),
            );
        },
    );
    view(
        ui,
        theme,
        "notifications-from-bar-with-sidebar · a top or bottom bar beside a left sidebar: the summary left the sidebar, the popup opens from the bar",
        |ui| with_sidebar(ui, theme),
    );
    view(
        ui,
        theme,
        "notifications-from-bar-over-status · the bottom bar's popup lies over the status bar and the work area",
        |ui| {
            labelled(
                ui,
                theme,
                "bottom bar · over the status bar and the work area, space-xs over the summary",
                &NotifWindow {
                    bars: BOTTOM,
                    size: frame_size(),
                    mode: Mode::Bottom,
                    summary_at_end: false,
                    scopes: scopes!("over_status"),
                },
            );
        },
    );
    view(
        ui,
        theme,
        "notifications-from-keys-no-summary · opened from the keys or the palette while no bar shows a summary (here the top bar that holds it is collapsed)",
        |ui| {
            labelled(
                ui,
                theme,
                "the top bar stays collapsed · space-xs inside the work area's left end, the bottom space-xs over the status bar",
                &keys_window(),
            );
        },
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "left sidebar",
                "on the summary's right · space-xs · bottoms aligned (as today)",
            ),
            (
                "right sidebar",
                "on the summary's left · space-xs · bottoms aligned",
            ),
            (
                "top bar",
                "below the summary · top = summary bottom + space-xs · left = summary left",
            ),
            (
                "bottom bar",
                "above the summary · bottom = summary top − space-xs · left = summary left · over the status bar and the work area",
            ),
            (
                "gap",
                "space-xs at the UI scale, the sidebar popup's gap (a dropdown's menu keeps 0: it is a menu)",
            ),
            (
                "then",
                "keepInRoom: inside the window below the title bar, each axis on its own, at its own size",
            ),
            ("summary", "draws its open look while the popup is open"),
            (
                "from the keys",
                "a summary in view: the same spot as a press · no bar shows a summary: opens anyway, no bar or widget brought out · work area's left end + space-xs, bottom = status bar top − space-xs",
            ),
            (
                "kit",
                "placeNotifications(side, anchor, size, room, gap) in ui_kits/terminal/bay.jsx",
            ),
        ],
        &[
            TokenChip::without_color("space-xs", "4, summary to popup"),
            TokenChip::without_color("notifications-popup-width", "352, the popup's own width"),
            TokenChip::without_color("shadow-popover", "the popup's shadow (anchored, no scrim)"),
        ],
    );
    spec::dont(
        ui,
        theme,
        "Don't open the popup toward the window's edge, center it on the summary, or put it on the summary's right in a top or bottom bar: it opens toward the work area from the summary's start, as a dropdown opens from its item.",
    );
}

#[cfg(test)]
#[path = "tests/layouts_bars_notify_tests.rs"]
mod tests;
