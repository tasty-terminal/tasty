//! Layouts › Bars and widgets › `main-window-bars-on-four-edges`와 `top-and-bottom-bars-one-row`. 정본
//! `layouts/bars.jsx`의 `MainWindowSpec`(조작 Stage `WindowDemo`, View `corners`·`corner-collapse`·
//! `bottom-bar-under-status-bar`)과 `BandSpec`(Stage, View `band-scales`)을 옮긴다.
//!
//! 네 변의 사각형은 본체와 같은 배치 계산 `tasty_bay_layout::solve`가 정한다. 상·하 바는 `band_height()` 두께로
//! `tasty_sidebar::draw_bar_view`가, 사이드바는 `draw_full_sidebar_view`가 그린다. 접힌 바는 자리를 내주고
//! 작업 영역 변에 `tasty_ui_widgets::bar_reopen_button` 탭 하나를 남긴다.

use tasty_bay_layout::{Bay, BayCorners, BayLayout, BaySide, CornerOwner, SolvedLayout, solve};
use tasty_settings::sidebar_width_for;
use tasty_sidebar::{BayWidget, SidebarScope, WorkAreaSide, paint_bay_separator};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::{LogicalPx, PhysicalPx};
use tasty_type_geometry::rect::PhysicalRect;
use tasty_ui_widgets::{
    BarReopenEdge, Button, ButtonVariant, ControlSize, bar_reopen_button, bar_reopen_rect,
};

use crate::catalog::components::chrome::sidebar::with_zoom;
use crate::catalog::components::{chrome::bar_reopen, chrome::titlebar};
use crate::catalog::layouts_bars::ui_zoom_for;
use crate::catalog::layouts_bars_band::{
    self as band, Band, COUNTS, Column, NONE_UNREAD, Slot, caption, view,
};
use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::i18n::t;

/// 정본 `WindowDemo`의 창 900 × 460.
const DEMO_W: LogicalPx = LogicalPx(900.0);
const DEMO_H: LogicalPx = LogicalPx(460.0);
/// 정본 View의 창: `corners` 600 × 360, `corner-collapse` 520 × 320, `bottom-bar-under-status-bar` 600 × 320.
const CORNERS_W: LogicalPx = LogicalPx(600.0);
const CORNERS_H: LogicalPx = LogicalPx(360.0);
/// `bar-toggle-commands`의 View `bar-toggle-what-it-does`도 같은 520 × 320이다.
pub(crate) const COLLAPSE_W: LogicalPx = LogicalPx(520.0);
pub(crate) const COLLAPSE_H: LogicalPx = LogicalPx(320.0);
/// 정본 `BandAtScale`의 바 폭 920.
const BAND_W: LogicalPx = LogicalPx(920.0);

/// 정본 `SCALES`의 sm·md·lg. 값은 설정의 UI 배율 키에서 읽는다.
const SCALES: [&str; 3] = ["small", "medium", "large"];

/// 한 변의 바 상태. 접힌 바는 자리를 내주고 다시 여는 탭을 남긴다.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Edge {
    #[default]
    Off,
    Open,
    Collapsed,
}

/// 네 변의 바.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Bars {
    pub(crate) left: Edge,
    pub(crate) right: Edge,
    pub(crate) top: Edge,
    pub(crate) bottom: Edge,
}

impl Bars {
    pub(crate) fn get(self, side: BaySide) -> Edge {
        match side {
            BaySide::Left => self.left,
            BaySide::Right => self.right,
            BaySide::Top => self.top,
            BaySide::Bottom => self.bottom,
        }
    }

    fn set(&mut self, side: BaySide, edge: Edge) {
        match side {
            BaySide::Left => self.left = edge,
            BaySide::Right => self.right = edge,
            BaySide::Top => self.top = edge,
            BaySide::Bottom => self.bottom = edge,
        }
    }
}

pub(crate) const SIDES: [BaySide; 4] =
    [BaySide::Left, BaySide::Right, BaySide::Top, BaySide::Bottom];

/// 정본 `corners`의 `{ tl, tr, bl, br }`. `true`면 상·하 바가 그 모서리를 갖는다.
pub(crate) const fn corners(tl: bool, tr: bool, bl: bool, br: bool) -> BayCorners {
    const fn owner(bars: bool) -> CornerOwner {
        if bars {
            CornerOwner::TopBottom
        } else {
            CornerOwner::LeftRight
        }
    }
    BayCorners {
        top_left: owner(tl),
        top_right: owner(tr),
        bottom_left: owner(bl),
        bottom_right: owner(br),
    }
}

/// 정본 `SIDES_OWN`: 사이드바가 네 모서리를 갖는다.
pub(crate) const SIDES_OWN: BayCorners = BayCorners::all(CornerOwner::LeftRight);

/// `bars`와 두께로 본체와 같은 배치를 만든다. 사이드바 두께는 폭 단계 px, 상·하 바 두께는 `band_height()`다.
pub(crate) fn layout(
    bars: Bars,
    corners: BayCorners,
    side_w: LogicalPx,
    band_h: LogicalPx,
) -> BayLayout {
    let bay = |side: BaySide| {
        let thickness = match side {
            BaySide::Left | BaySide::Right => side_w,
            BaySide::Top | BaySide::Bottom => band_h,
        };
        match bars.get(side) {
            Edge::Off => None,
            Edge::Open => Some(Bay::shown(thickness)),
            Edge::Collapsed => Some(Bay {
                thickness,
                hidden: true,
            }),
        }
    };
    BayLayout {
        left: bay(BaySide::Left),
        right: bay(BaySide::Right),
        top: bay(BaySide::Top),
        bottom: bay(BaySide::Bottom),
        corners,
    }
}

/// 갤러리 좌표 `bounds` 안에서 `solve`를 부른다. 갤러리는 논리 좌표를 배율 1의 물리 좌표로 넘긴다.
pub(crate) fn solve_in(layout: &BayLayout, bounds: egui::Rect) -> SolvedLayout {
    solve(
        layout,
        PhysicalRect {
            x: PhysicalPx(0.0),
            y: PhysicalPx(0.0),
            width: PhysicalPx(bounds.width()),
            height: PhysicalPx(bounds.height()),
        },
        1.0,
    )
}

/// `solve`가 낸 사각형을 `bounds` 기준 갤러리 좌표로 옮긴다.
pub(crate) fn to_rect(rect: PhysicalRect, bounds: egui::Rect) -> egui::Rect {
    egui::Rect::from_min_size(
        bounds.min + egui::vec2(rect.x.0, rect.y.0),
        egui::vec2(rect.width.0, rect.height.0),
    )
}

pub(crate) fn reopen_edge(side: BaySide) -> BarReopenEdge {
    match side {
        BaySide::Left => BarReopenEdge::Left,
        BaySide::Right => BarReopenEdge::Right,
        BaySide::Top => BarReopenEdge::Top,
        BaySide::Bottom => BarReopenEdge::Bottom,
    }
}

/// 다시 여는 탭의 툴팁 문구.
pub(crate) fn reopen_label(side: BaySide) -> &'static str {
    match side {
        BaySide::Left | BaySide::Right => t("sidebar.show_button"),
        BaySide::Top => t("sidebar.show_top_bar_button"),
        BaySide::Bottom => t("sidebar.show_bottom_bar_button"),
    }
}

/// 사이드바 탭의 세로 자리. 접기 버튼이 섰던 높이(바가 열려 있을 때의 바 위 끝 + `button_top`)를 작업 영역 위
/// 끝에서 잰 값이다. 바가 모서리를 가졌다가 접히면 작업 영역 위 끝이 바뀌므로, 같은 배치에서 그 바만 연 사각형을
/// `solve`로 다시 구해 읽는다.
pub(crate) fn sidebar_tab_along(
    layout: &BayLayout,
    bounds: egui::Rect,
    side: BaySide,
    work: egui::Rect,
    button_top: f32,
) -> Option<f32> {
    let mut open = *layout;
    let bay = Some(Bay::shown(layout.bay(side)?.thickness));
    match side {
        BaySide::Left => open.left = bay,
        BaySide::Right => open.right = bay,
        _ => return None,
    }
    let rect = to_rect(solve_in(&open, bounds).bay(side)?, bounds);
    Some(rect.top() + button_top - work.top())
}

/// 그린 메인 창의 사각형들. 시험만 읽는다.
#[cfg_attr(not(test), allow(dead_code))] // 이유: 그린 사각형은 시험만 읽고 표본 그리기는 버린다
#[derive(Debug, Clone, Copy)]
pub(crate) struct WindowRects {
    pub(crate) bounds: egui::Rect,
    pub(crate) bays: [Option<egui::Rect>; 4],
    pub(crate) work: egui::Rect,
    pub(crate) status: egui::Rect,
}

#[cfg(test)]
impl WindowRects {
    pub(crate) fn bay(&self, side: BaySide) -> Option<egui::Rect> {
        self.bays[SIDES.iter().position(|s| *s == side).unwrap_or(0)]
    }
}

/// 메인 창 표본 하나의 입력.
pub(crate) struct MainWindow {
    pub(crate) bars: Bars,
    pub(crate) corners: BayCorners,
    /// 사이드바 폭 단계.
    pub(crate) step: &'static str,
    pub(crate) size: egui::Vec2,
    pub(crate) title_bar: bool,
    /// 바마다 다른 `SidebarScope`(왼쪽·오른쪽·위·아래).
    pub(crate) scopes: [&'static str; 4],
}

macro_rules! scopes {
    ($name:literal) => {
        [
            concat!("gallery.bars.window.", $name, ".left"),
            concat!("gallery.bars.window.", $name, ".right"),
            concat!("gallery.bars.window.", $name, ".top"),
            concat!("gallery.bars.window.", $name, ".bottom"),
        ]
    };
}

/// 정본 `BAR_WIDGETS.top`: 로고, 알림(수), 기본 도구 모음과 Collapse.
fn top_items() -> [tasty_sidebar::ToolbarItemSpec<'static>; 5] {
    [
        band::tools(),
        band::plugins(0),
        band::accounts(),
        band::settings(),
        band::collapse(BaySide::Top),
    ]
}

/// 정본 `BAR_WIDGETS.bottom`: Palette, Plugins(수 2), Collapse.
fn bottom_items() -> [tasty_sidebar::ToolbarItemSpec<'static>; 3] {
    [
        band::palette(),
        band::plugins(2),
        band::collapse(BaySide::Bottom),
    ]
}

/// `rect`에 `side` 변의 바를 정본 `BAR_WIDGETS`의 위젯으로 그린다. 왼쪽은 기본 사이드바(로고·워크스페이스·알림·도구
/// 모음), 오른쪽은 워크스페이스·알림·도구 모음, 위·아래는 가로 바다.
pub(crate) fn paint_bar(
    ui: &mut egui::Ui,
    th: &Theme,
    side: BaySide,
    rect: egui::Rect,
    scope: &'static str,
) {
    let scope = SidebarScope(scope);
    match side {
        BaySide::Left | BaySide::Right => {
            let (widgets, summary): (&[BayWidget], _) = if side == BaySide::Left {
                (
                    &tasty_sidebar::DEFAULT_STACK,
                    band::summary(COUNTS, true, false),
                )
            } else {
                (
                    &[
                        BayWidget::Workspaces,
                        BayWidget::Notifications,
                        BayWidget::Toolbar,
                    ],
                    band::summary(NONE_UNREAD, false, false),
                )
            };
            paint_side_column(
                ui,
                th,
                rect,
                &Column {
                    scope,
                    side,
                    width: LogicalPx(rect.width()),
                    widgets,
                    summary: &summary,
                    lengths: &[],
                    items: None,
                    plugin_alert: 0,
                    tools_open: false,
                },
            );
        }
        BaySide::Top => {
            let items = top_items();
            let summary = band::summary(COUNTS, false, false);
            drop(band::paint_band(
                ui,
                th,
                rect,
                &Band {
                    scope,
                    bar: "top",
                    side,
                    slots: &[Slot::logo(), Slot::notifications(), Slot::toolbar(&items)],
                    summary: &summary,
                    open_tools: None,
                },
            ));
        }
        BaySide::Bottom => {
            let items = bottom_items();
            let summary = band::summary(NONE_UNREAD, false, false);
            drop(band::paint_band(
                ui,
                th,
                rect,
                &Band {
                    scope,
                    bar: "bottom",
                    side,
                    slots: &[Slot::toolbar(&items)],
                    summary: &summary,
                    open_tools: None,
                },
            ));
        }
    }
}

/// 메인 창 안 사이드바 하나: 바탕 `bg-sidebar`, 위젯 열, 작업 영역 쪽 1px 구분선.
pub(crate) fn paint_side_column(
    ui: &mut egui::Ui,
    th: &Theme,
    rect: egui::Rect,
    column: &Column<'_>,
) {
    ui.painter()
        .rect_filled(rect, 0.0, th.bg_sidebar().to_egui());
    band::paint_column(ui, th, rect, column);
    paint_bay_separator(
        &ui.painter_at(rect),
        rect,
        WorkAreaSide::facing(column.side),
        egui::Stroke::new(
            th.border_width.value(),
            th.separator.to_egui_premultiplied(),
        ),
    );
}

/// 정본 `MainWindow`: 테두리 안에 (타이틀바), 네 변의 바, 가운데 작업 영역(탭 줄·터미널·상태바). 접힌 바는 작업
/// 영역 변에 다시 여는 탭을 남긴다. 바는 정본 `BAR_WIDGETS`의 위젯이다([`paint_bar`]).
pub(crate) fn main_window(ui: &mut egui::Ui, th: &Theme, win: &MainWindow) -> WindowRects {
    main_window_with(ui, th, win, paint_bar)
}

/// [`main_window`]에서 열린 바를 `paint`로 그린다. 정본 `MainWindow`의 `barWidgets`처럼 바마다 다른 위젯을 줄 때
/// 쓴다. `paint`는 변, 바 사각형, 그 바의 `SidebarScope` 이름을 받는다.
pub(crate) fn main_window_with(
    ui: &mut egui::Ui,
    th: &Theme,
    win: &MainWindow,
    mut paint: impl FnMut(&mut egui::Ui, &Theme, BaySide, egui::Rect, &'static str),
) -> WindowRects {
    let border = th.border_width.value();
    let (frame, _) = ui.allocate_exact_size(
        win.size + egui::vec2(border, border) * 2.0,
        egui::Sense::hover(),
    );
    let inner = frame.shrink(border);
    ui.painter().rect_filled(inner, 0.0, th.bg_app().to_egui());
    let mut bounds = inner;
    if win.title_bar {
        let title = egui::Rect::from_min_size(
            inner.min,
            egui::vec2(inner.width(), th.titlebar_height.value()),
        );
        titlebar::paint_title_bar(&ui.painter_at(title), th, title);
        bounds.min.y = title.bottom();
    }
    let layout = layout(
        win.bars,
        win.corners,
        sidebar_width_for(win.step),
        th.band_height(),
    );
    let solved = solve_in(&layout, bounds);
    let work = to_rect(solved.center, bounds);
    let status = bar_reopen::paint_work_area(ui, th, work);
    let mut bays = [None; 4];
    for (i, (side, scope)) in SIDES.into_iter().zip(win.scopes).enumerate() {
        if let Some(rect) = solved.bay(side) {
            let rect = to_rect(rect, bounds);
            paint(ui, th, side, rect, scope);
            bays[i] = Some(rect);
        }
    }
    for side in SIDES {
        if win.bars.get(side) != Edge::Collapsed {
            continue;
        }
        let along = sidebar_tab_along(&layout, bounds, side, work, th.spacing_md.value());
        let edge = reopen_edge(side);
        let rect = bar_reopen_rect(th, work, edge, along);
        drop(bar_reopen_button(ui, th, rect, edge, reopen_label(side)));
    }
    band::frame_stroke(ui, th, frame);
    WindowRects {
        bounds,
        bays,
        work,
        status,
    }
}

/// 캡션과 메인 창 하나.
pub(crate) fn labelled(ui: &mut egui::Ui, th: &Theme, label: &str, win: &MainWindow) {
    spec::cluster(ui, th, label, |ui| {
        main_window(ui, th, win);
    });
}

/// 조작 Stage의 선택값. 정본 `WindowDemo`처럼 바마다 켜고 끄며, 모서리마다 두 바 중 하나에 준다.
#[derive(Clone, Copy)]
struct Demo {
    bars: Bars,
    corners: BayCorners,
}

impl Default for Demo {
    fn default() -> Self {
        Self {
            bars: Bars {
                left: Edge::Open,
                ..Bars::default()
            },
            corners: SIDES_OWN,
        }
    }
}

fn toggle(ui: &mut egui::Ui, th: &Theme, label: &str, on: bool) -> bool {
    let variant = if on {
        ButtonVariant::Primary
    } else {
        ButtonVariant::Secondary
    };
    Button::new(label)
        .variant(variant)
        .size(ControlSize::Sm)
        .show(ui, th)
        .clicked()
}

fn window_demo(ui: &mut egui::Ui, th: &Theme) {
    let key = egui::Id::unique("gallery.bars.window_demo");
    let mut demo = ui.data(|d| d.get_temp::<Demo>(key)).unwrap_or_default();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = th.spacing_xs.value();
        caption(ui, th, "bars");
        for (side, name) in [
            (BaySide::Left, "left"),
            (BaySide::Top, "top"),
            (BaySide::Right, "right"),
            (BaySide::Bottom, "bottom"),
        ] {
            let on = demo.bars.get(side) == Edge::Open;
            if toggle(ui, th, name, on) {
                demo.bars.set(side, if on { Edge::Off } else { Edge::Open });
            }
        }
        ui.add_space(th.spacing_lg.value());
        caption(ui, th, "corners");
        let c = &mut demo.corners;
        for (name, owner, bars, sides) in [
            ("tl", &mut c.top_left, "top", "left"),
            ("tr", &mut c.top_right, "top", "right"),
            ("bl", &mut c.bottom_left, "bottom", "left"),
            ("br", &mut c.bottom_right, "bottom", "right"),
        ] {
            let who = if *owner == CornerOwner::TopBottom {
                bars
            } else {
                sides
            };
            if Button::new(&format!("{name}: {who}"))
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .show(ui, th)
                .clicked()
            {
                *owner = if *owner == CornerOwner::TopBottom {
                    CornerOwner::LeftRight
                } else {
                    CornerOwner::TopBottom
                };
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(key, demo));
    caption(ui, th, "main window");
    main_window(
        ui,
        th,
        &MainWindow {
            bars: demo.bars,
            corners: demo.corners,
            step: "medium",
            size: egui::vec2(DEMO_W.value(), DEMO_H.value()),
            title_bar: true,
            scopes: scopes!("demo"),
        },
    );
}

const ALL_OPEN: Bars = Bars {
    left: Edge::Open,
    right: Edge::Open,
    top: Edge::Open,
    bottom: Edge::Open,
};

/// 정본 `corners` View의 섞인 모서리: 왼쪽 위 상단, 오른쪽 위 오른쪽, 왼쪽 아래 왼쪽, 오른쪽 아래 하단.
pub(crate) const MIXED: BayCorners = corners(true, false, false, true);

fn corner_views(ui: &mut egui::Ui, th: &Theme) {
    let size = egui::vec2(CORNERS_W.value(), CORNERS_H.value());
    let win = |corners, scopes| MainWindow {
        bars: ALL_OPEN,
        corners,
        step: "narrow",
        size,
        title_bar: false,
        scopes,
    };
    labelled(
        ui,
        th,
        "sidebars take the corners",
        &win(SIDES_OWN, scopes!("own")),
    );
    labelled(
        ui,
        th,
        "top and bottom bars take the corners",
        &win(corners(true, true, true, true), scopes!("bars")),
    );
    labelled(
        ui,
        th,
        "mixed: top-left top, top-right right, bottom-left left, bottom-right bottom",
        &win(MIXED, scopes!("mixed")),
    );
}

fn corner_collapse(ui: &mut egui::Ui, th: &Theme) {
    let size = egui::vec2(COLLAPSE_W.value(), COLLAPSE_H.value());
    let top_corner = corners(true, false, false, false);
    let win = |bars, corners, scopes| MainWindow {
        bars,
        corners,
        step: "narrow",
        size,
        title_bar: false,
        scopes,
    };
    labelled(
        ui,
        th,
        "top bar takes the top-left corner",
        &win(
            Bars {
                left: Edge::Open,
                top: Edge::Open,
                ..Bars::default()
            },
            top_corner,
            scopes!("tl_top"),
        ),
    );
    labelled(
        ui,
        th,
        "top bar collapsed: the left sidebar runs to the top, the tab at the top end's right",
        &win(
            Bars {
                left: Edge::Open,
                top: Edge::Collapsed,
                ..Bars::default()
            },
            top_corner,
            scopes!("top_collapsed"),
        ),
    );
    labelled(
        ui,
        th,
        "left sidebar takes the corner and collapses: the top bar runs to the left, the tab moves down with the work area's edge",
        &win(
            Bars {
                left: Edge::Collapsed,
                top: Edge::Open,
                ..Bars::default()
            },
            SIDES_OWN,
            scopes!("left_collapsed"),
        ),
    );
}

fn bottom_bar_under_status_bar(ui: &mut egui::Ui, th: &Theme) {
    labelled(
        ui,
        th,
        "left sidebar and bottom bar, with the title bar",
        &MainWindow {
            bars: Bars {
                left: Edge::Open,
                bottom: Edge::Open,
                ..Bars::default()
            },
            corners: SIDES_OWN,
            step: "narrow",
            size: egui::vec2(CORNERS_W.value(), COLLAPSE_H.value()),
            title_bar: true,
            scopes: scopes!("status"),
        },
    );
}

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Column, |ui| window_demo(ui, theme));
    view(
        ui,
        theme,
        "corners · the four bars: the sidebars take every corner, the top and bottom bars take every corner, a mix",
        |ui| corner_views(ui, theme),
    );
    view(
        ui,
        theme,
        "corner-collapse · a bar that holds a corner collapses: the bar it meets runs on to the edge",
        |ui| corner_collapse(ui, theme),
    );
    view(
        ui,
        theme,
        "bottom-bar-under-status-bar · the bottom bar comes below the status bar; the title bar stays on top",
        |ui| bottom_bar_under_status_bar(ui, theme),
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "edges",
                "left and right: sidebar · top: top bar · bottom: bottom bar; an edge with no bar takes no room",
            ),
            (
                "corners",
                "per corner, one of the two bars that meet there; any mix",
            ),
            (
                "collapsed bar",
                "leaves its corner; the bar it meets runs on to the edge",
            ),
            ("title bar", "above every bar, unchanged"),
            (
                "status bar",
                "the work area's bottom row, above a bottom bar, unchanged",
            ),
            (
                "default",
                "left sidebar: logo, workspaces, notifications, toolbar",
            ),
        ],
        &[],
    );
    spec::note(
        ui,
        theme,
        "The corner rule needs no drawing of its own: a bar that takes a corner simply runs to the window's edge on that end, and the other bar starts at its side, with the same 1px separator a bar always draws toward the work area. A bar is never drawn over another.",
    );
}

/// 정본 `BandAtScale`: UI 배율 하나에서 폭 920의 상단바나 하단바 하나.
fn band_at_scale(
    ui: &mut egui::Ui,
    theme: &Theme,
    scale: &str,
    side: BaySide,
    scope: &'static str,
) {
    let zoom = ui_zoom_for(scale);
    let th = with_zoom(theme, theme.ui_zoom * zoom);
    let name = if side == BaySide::Top {
        "top"
    } else {
        "bottom"
    };
    // 정본처럼 높이를 소수 한 자리로 반올림해 적는다. 값은 그린 `band_height()`다.
    let height = (th.band_height().value() * 10.0).round() / 10.0;
    let label = format!("{name} bar · UI scale {zoom} · height {height}");
    spec::wrap_item(ui, |ui| {
        ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
        caption(ui, theme, &label);
        let border = th.border_width.value();
        let (frame, _) = ui.allocate_exact_size(
            egui::vec2(BAND_W.value(), th.band_height().value()) + egui::vec2(border, border) * 2.0,
            egui::Sense::hover(),
        );
        paint_bar(ui, &th, side, frame.shrink(border), scope);
        band::frame_stroke(ui, &th, frame);
    });
}

/// `top-and-bottom-bars-one-row`의 그리기.
pub fn draw_band(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Column, |ui| {
        band_at_scale(
            ui,
            theme,
            "medium",
            BaySide::Top,
            "gallery.bars.band.stage_top",
        );
        band_at_scale(
            ui,
            theme,
            "medium",
            BaySide::Bottom,
            "gallery.bars.band.stage_bottom",
        );
    });
    view(
        ui,
        theme,
        "band-scales · the top bar at the three UI scales",
        |ui| {
            const SCOPES: [&str; 3] = [
                "gallery.bars.band.small",
                "gallery.bars.band.medium",
                "gallery.bars.band.large",
            ];
            for (scale, scope) in SCALES.into_iter().zip(SCOPES) {
                band_at_scale(ui, theme, scale, BaySide::Top, scope);
            }
        },
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "height",
                "band-height 32 inside the UI zoom: 27.2 · 32 · 38.4 at 0.85 · 1 · 1.2",
            ),
            ("ends", "band-pad-x 8"),
            ("separator", "1px on the side toward the work area"),
            (
                "widget split",
                "1px, band-separator-inset 8 from the top and bottom",
            ),
            (
                "may hold",
                "logo, notifications, toolbars; not the workspace widget",
            ),
        ],
        &[
            TokenChip::without_color("band-height", "32, inside the UI zoom"),
            TokenChip::without_color("band-pad-x", "8"),
            TokenChip::without_color("band-separator-inset", "8"),
        ],
    );
    spec::dont(
        ui,
        theme,
        "Don't add a height setting for the top and bottom bars: their one row is as tall as its tallest control, and the UI scale already sizes it.",
    );
}

#[cfg(test)]
#[path = "tests/layouts_bars_window_tests.rs"]
mod tests;
