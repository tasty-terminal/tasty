//! Layouts › Bars and widgets › `bar-and-widget-overflow`. 정본 `layouts/bars.jsx`의 `FitSpec`을 옮긴다: Stage(바보다
//! 긴 위젯의 상단바)와 네 View(`sidebar-scrolls`, `bar-room-left`, `widget-content-fit`,
//! `toolbar-start-length-across`).
//!
//! 가로 바는 `tasty_sidebar::draw_bar_view`가, 세로 사이드바는 `SidebarFullProps::draw_with`가 위젯 길이와 도구
//! 모음 항목을 받아 그린다(넘치면 바 길이 방향으로 스크롤, 내용이 위젯보다 길면 위젯 끝에서 자름).

use tasty_bay_layout::BaySide;
use tasty_sidebar::{BayWidget, SidebarScope, ToolbarItemSpec};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

use crate::catalog::layouts_bars_band::{
    self as band, Band, COUNTS, Column, NONE_UNREAD, Slot, caption, view,
};
use crate::catalog::spec::{self, StageVariant};

/// 정본 표본 액자: 상단바 폭 520, 하단바 폭 720, 사이드바 높이 300.
const BAND_W: LogicalPx = LogicalPx(520.0);
const WIDE_BAND_W: LogicalPx = LogicalPx(720.0);
const COLUMN_H: LogicalPx = LogicalPx(300.0);
/// 정본 `widget-content-fit`의 위젯 길이(UI 배율 안쪽): 알림 120, 도구 모음 160·360, 사이드바 도구 모음 64.
const NOTIF_LEN: LogicalPx = LogicalPx(120.0);
const TOOLBAR_LEN: LogicalPx = LogicalPx(160.0);
const TOOLBAR_LONG_LEN: LogicalPx = LogicalPx(360.0);
const SIDE_TOOLBAR_LEN: LogicalPx = LogicalPx(64.0);
/// 정본 `sidebar-scrolls`의 워크스페이스 위젯 길이 140(UI 배율 안쪽).
const WORKSPACES_LEN: LogicalPx = LogicalPx(140.0);

/// 정본 `sidebar-scrolls`의 위젯: 로고, 워크스페이스(길이 140), 알림, `many` 도구 모음.
pub(crate) const SCROLLS_WIDGETS: [BayWidget; 4] = [
    BayWidget::Header,
    BayWidget::Workspaces,
    BayWidget::Notifications,
    BayWidget::Toolbar,
];
pub(crate) const SCROLLS_LENGTHS: [Option<LogicalPx>; 4] = [None, Some(WORKSPACES_LEN), None, None];
/// 정본 `widget-content-fit` 사이드바 액자의 위젯: 도구 모음(길이 64), 알림(길이 120).
pub(crate) const CUT_WIDGETS: [BayWidget; 2] = [BayWidget::Toolbar, BayWidget::Notifications];
pub(crate) const CUT_LENGTHS: [Option<LogicalPx>; 2] = [Some(SIDE_TOOLBAR_LEN), Some(NOTIF_LEN)];

/// 정본 `many`: 기본 도구 모음에 Git·Palette와 Collapse를 더한 항목.
fn many(side: BaySide) -> [ToolbarItemSpec<'static>; 6] {
    [
        band::tools(),
        band::plugins(0),
        band::settings(),
        band::git(),
        band::palette(),
        band::collapse(side),
    ]
}

/// 캡션 한 줄과 그 아래 표본 하나(정본 `<span style={cap}>`와 액자).
fn captioned(ui: &mut egui::Ui, th: &Theme, label: &str, body: impl FnOnce(&mut egui::Ui)) {
    spec::wrap_item(ui, |ui| {
        ui.spacing_mut().item_spacing.y = th.spacing_xs.value();
        caption(ui, th, label);
        body(ui);
    });
}

/// 정본 Stage: 폭 520의 상단바에 바보다 긴 위젯. 바가 가로로 스크롤한다.
fn stage(ui: &mut egui::Ui, th: &Theme) {
    let items = many(BaySide::Top);
    let summary = band::summary(COUNTS, false, false);
    captioned(
        ui,
        th,
        "top bar, 520 wide, widgets longer than the bar · scrolls across",
        |ui| {
            band::framed_band(
                ui,
                th,
                BAND_W,
                &Band {
                    scope: SidebarScope("gallery.bars.fit.stage"),
                    bar: "top",
                    side: BaySide::Top,
                    slots: &[Slot::logo(), Slot::notifications(), Slot::toolbar(&items)],
                    summary: &summary,
                    open_tools: None,
                },
            );
        },
    );
}

/// 위젯이 사이드바보다 길 때: 워크스페이스 길이 140과 여섯 항목의 도구 모음이 높이 300보다 길어 바가 세로로
/// 스크롤한다.
/// 바 사각형과 바가 세로로 스크롤하는지를 돌려준다.
pub(crate) fn sidebar_scrolls(ui: &mut egui::Ui, th: &Theme) -> (egui::Rect, bool) {
    let summary = band::summary(COUNTS, true, false);
    let items = many(BaySide::Left);
    let mut bar = (egui::Rect::NOTHING, false);
    spec::wrap_item(ui, |ui| {
        bar = band::framed_column(
            ui,
            th,
            COLUMN_H,
            &Column {
                scope: SCROLLS_SCOPE,
                side: BaySide::Left,
                width: th.sidebar_width_narrow(),
                widgets: &SCROLLS_WIDGETS,
                summary: &summary,
                lengths: &SCROLLS_LENGTHS,
                items: Some(&items),
                plugin_alert: 0,
                tools_open: false,
            },
        );
    });
    bar
}

pub(crate) const SCROLLS_SCOPE: SidebarScope = SidebarScope("gallery.bars.fit.scrolls");
pub(crate) const CUT_SCOPE: SidebarScope = SidebarScope("gallery.bars.fit.side_cut");

/// 정본 `widget-content-fit`의 사이드바 액자: 도구 모음 길이 64에서 셋째 행(Settings)이 위젯 끝에서 잘리고, 알림은
/// 길이 120에 선다.
/// 바 사각형과 바가 세로로 스크롤하는지를 돌려준다.
pub(crate) fn sidebar_cut(ui: &mut egui::Ui, th: &Theme) -> (egui::Rect, bool) {
    let summary = band::summary(COUNTS, true, false);
    band::framed_column(
        ui,
        th,
        COLUMN_H,
        &Column {
            scope: CUT_SCOPE,
            side: BaySide::Left,
            width: th.sidebar_width_narrow(),
            widgets: &CUT_WIDGETS,
            summary: &summary,
            lengths: &CUT_LENGTHS,
            items: None,
            plugin_alert: 0,
            tools_open: false,
        },
    )
}

/// 위젯이 바보다 짧을 때: 바 시작에서부터 서고 나머지는 바 바탕이다.
fn bar_room_left(ui: &mut egui::Ui, th: &Theme) {
    let summary = band::summary(NONE_UNREAD, false, false);
    spec::wrap_item(ui, |ui| {
        band::framed_column(
            ui,
            th,
            COLUMN_H,
            &Column {
                scope: SidebarScope("gallery.bars.fit.room_left"),
                side: BaySide::Left,
                width: th.sidebar_width_narrow(),
                widgets: &[BayWidget::Header, BayWidget::Toolbar],
                summary: &summary,
                lengths: &[],
                items: None,
                plugin_alert: 0,
                tools_open: false,
            },
        );
    });
    let items = [band::tools(), band::collapse(BaySide::Bottom)];
    spec::wrap_item(ui, |ui| {
        band::framed_band(
            ui,
            th,
            WIDE_BAND_W,
            &Band {
                scope: SidebarScope("gallery.bars.fit.room_bottom"),
                bar: "bottom",
                side: BaySide::Bottom,
                slots: &[Slot::toolbar(&items)],
                summary: &summary,
                open_tools: None,
            },
        );
    });
}

/// 위젯 안: 길이보다 긴 내용은 위젯 끝에서 잘리고, 짧은 내용은 위젯 시작에서부터 선다.
fn widget_content_fit(ui: &mut egui::Ui, th: &Theme) {
    let counts = band::summary(COUNTS, false, false);
    let toolbar = band::default_toolbar(0);
    spec::wrap_item(ui, |ui| {
        ui.spacing_mut().item_spacing.y = th.spacing_xs.value();
        caption(
            ui,
            th,
            "top bar · notifications at length 120: the label gives way to nothing, the bell and the counts keep their size, and the last count is cut at the widget's end",
        );
        band::framed_band(
            ui,
            th,
            BAND_W,
            &Band {
                scope: SidebarScope("gallery.bars.fit.cut"),
                bar: "top",
                side: BaySide::Top,
                slots: &[
                    Slot::notifications().at(NOTIF_LEN),
                    Slot::toolbar(&toolbar).at(TOOLBAR_LEN),
                ],
                summary: &counts,
                open_tools: None,
            },
        );
        caption(
            ui,
            th,
            "the toolbar beside it at length 160: every label gives way (Tools to nothing, Plugins and Settings to their first letter) and no item is cut",
        );
    });
    let one = [band::tools()];
    captioned(
        ui,
        th,
        "top bar · toolbar at length 360 (shorter content: it stands from the start)",
        |ui| {
            band::framed_band(
                ui,
                th,
                BAND_W,
                &Band {
                    scope: SidebarScope("gallery.bars.fit.short"),
                    bar: "top",
                    side: BaySide::Top,
                    slots: &[Slot::toolbar(&one).at(TOOLBAR_LONG_LEN), Slot::logo()],
                    summary: &counts,
                    open_tools: None,
                },
            );
        },
    );
    captioned(
        ui,
        th,
        "sidebar · toolbar at length 64: the third row, Settings, is cut at the widget's end · notifications at length 120: the label ends in …",
        |ui| {
            sidebar_cut(ui, th);
        },
    );
}

/// 정본 `toolbar-start-length-across`: 상단바(폭 520)로 옮긴 도구 모음 1. 길이는 앱과 같은 규칙
/// (`tasty_settings::start_length`: 표 길이 272와 UI 배율 1에서 잰 항목 길이를 4로 올린 값 중 큰 값)으로 정하므로
/// 라벨이 모두 온전하다.
fn toolbar_start_length_across(ui: &mut egui::Ui, th: &Theme) {
    let counts = band::summary(COUNTS, false, false);
    let toolbar = band::default_toolbar(0);
    let measured = band::content_length(ui, th, &counts, 0, &Slot::toolbar(&toolbar)) / th.ui_zoom;
    let content = |_: tasty_settings::WidgetKind, _: &[String]| measured;
    let start = match tasty_settings::start_length(
        tasty_settings::WidgetKind::Toolbar,
        tasty_settings::BarEdge::Top,
        &content,
        &[],
    ) {
        tasty_settings::WidgetLength::Px(px) => px as f32,
        tasty_settings::WidgetLength::Fill => measured,
    };
    captioned(
        ui,
        th,
        "Toolbar 1 moved to the top bar: the app starts it at the larger of 272 and its items' length measured in the app, so every label starts whole",
        |ui| {
            band::framed_band(
                ui,
                th,
                BAND_W,
                &Band {
                    scope: SidebarScope("gallery.bars.fit.start_across"),
                    bar: "top",
                    side: BaySide::Top,
                    slots: &[Slot::toolbar(&toolbar).at(LogicalPx(start))],
                    summary: &counts,
                    open_tools: None,
                },
            );
        },
    );
}

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Solo, |ui| stage(ui, theme));
    view(
        ui,
        theme,
        "sidebar-scrolls · a sidebar whose widgets are longer than it: the bar scrolls down",
        |ui| {
            sidebar_scrolls(ui, theme);
        },
    );
    view(
        ui,
        theme,
        "bar-room-left · widgets shorter than the bar: they stand from its start",
        |ui| bar_room_left(ui, theme),
    );
    view(
        ui,
        theme,
        "widget-content-fit · inside a widget: content longer than its length is cut at its end, content shorter stands from its start",
        |ui| widget_content_fit(ui, theme),
    );
    view(
        ui,
        theme,
        "toolbar-start-length-across · a toolbar's start length across a top or bottom bar: the larger of 272 and its items' length in the app, so every label starts whole",
        |ui| toolbar_start_length_across(ui, theme),
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "widget length",
                "the user's, inside the UI zoom; never follows the content",
            ),
            (
                "start length across",
                "Logo, Notifications and a toolbar start at the larger of their table length (Bars) and their content's length in the app, at UI scale 1, rounded up to 4px; after that the length is the user's",
            ),
            (
                "bar too short",
                "the bar scrolls along its length, thin scrollbar (.tasty-scroll)",
            ),
            (
                "bar too long",
                "widgets stand from the start; the rest is bar ground",
            ),
            (
                "content too long",
                "cut at the widget's end; text ellipsizes first",
            ),
            ("content too short", "stands from the widget's start"),
            ("workspaces", "scrolls its own rows"),
        ],
        &[],
    );
    spec::note(
        ui,
        theme,
        "The scrollbar is the one mark of a cut, as on every other scroll box in the app; a fade or an arrow would be a second vocabulary for the same fact. Lengths sit inside the UI zoom so a widget holds the same content at every scale, and a larger scale takes more of the bar.",
    );
}

#[cfg(test)]
#[path = "tests/layouts_bars_fit_tests.rs"]
mod tests;
