//! 접힌 바를 다시 여는 탭. 본체와 같은 `tasty_ui_widgets::bar_reopen_rect`·`paint_bar_reopen`으로 그린다.
//! 정본 표본 `bar-reopen-button-one-tab-on-each-edge`의 `edges`(변마다 작업 영역 프레임 하나)·`open`(네 변의 바가
//! 열린 프레임)·`states`(네 변의 rest·hover·press)와 `bar-reopen-button-place-along-the-edge`의 프레임을 옮긴다.
//! 작업 영역은 정본 `WorkArea`처럼 탭 줄·터미널 바탕·상태 바다. 프레임의 네 변 사각형은 본체와 같은
//! `tasty_bay_layout::solve`가 정한다(사이드바가 모서리를 갖는다). 하단바의 두 프레임은 상태 바 자리에 본체와 같은
//! `draw_status_bar_view`를 그리고, 하단바가 접힌 프레임은 첫 칸을 탭 끝과 `space-xs` 뒤로 민다(정본 `leadInset`).

use tasty_bay_layout::{BayCorners, BaySide, CornerOwner};
use tasty_sidebar::{SidebarScope, WorkAreaSide, paint_bay_separator};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{BarReopenEdge, BarReopenState, bar_reopen_rect, paint_bar_reopen};

use crate::catalog::components::chrome::tab_bar::{CellCfg, tab_cell};
use crate::catalog::layouts_bars_band::{self as band, Band, NONE_UNREAD, Slot};
use crate::catalog::layouts_bars_tips::collapse_button;
use crate::catalog::layouts_bars_window::{
    Bars, Edge, SIDES, layout, reopen_edge, sidebar_tab_along, solve_in, to_rect,
};
use crate::catalog::spec::{self, StageVariant, TokenChip};

/// 정본 `Frame`의 폭·높이(`size-288` × `size-180`).
const FRAME_W: LogicalPx = LogicalPx(288.0);
const FRAME_H: LogicalPx = LogicalPx(180.0);
/// 정본 `SIDE`(`size-96`): 프레임 안 사이드바 열의 폭.
const SIDE_W: LogicalPx = LogicalPx(96.0);

/// 정본 `Frame corners="sides"`: 사이드바가 네 모서리를 갖는다.
const SIDES_OWN: BayCorners = BayCorners::all(CornerOwner::LeftRight);

/// 사이드바 열에서 접기 버튼이 선 자리(정본 `button`). 접힌 사이드바의 탭 높이도 이것으로 정한다.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Button {
    /// 머리(기본). 탭은 그 높이(`space-md`)에 선다.
    Head,
    /// 발. 탭은 정본 `FOOT`(100%)처럼 변 끝을 넘겨 주고 아래 끝 여백 안에 붙는다.
    Foot,
    /// 버튼 없이 단축키로 접었다. 탭은 위 끝이다.
    None,
}

/// 프레임 하나: 네 변의 바 상태와 왼쪽·오른쪽 사이드바의 접기 버튼 자리. `status`면 상태 바 자리에 공용 상태
/// 표시줄을 그린다(정본 `status`).
struct Frame {
    label: &'static str,
    bars: Bars,
    left: Button,
    right: Button,
    status: bool,
}

const fn frame_of(label: &'static str, bars: Bars) -> Frame {
    Frame {
        label,
        bars,
        left: Button::Head,
        right: Button::Head,
        status: false,
    }
}

const fn bars(left: Edge, right: Edge, top: Edge, bottom: Edge) -> Bars {
    Bars {
        left,
        right,
        top,
        bottom,
    }
}

use Edge::{Collapsed as C, Off as O, Open as P};

/// 정본 `edges`: 변마다 바 하나가 접혔다.
const EDGES: [Frame; 4] = [
    frame_of("left sidebar collapsed", bars(C, O, O, O)),
    frame_of("right sidebar collapsed", bars(O, C, O, O)),
    frame_of("top bar collapsed", bars(O, O, C, O)),
    frame_of("bottom bar collapsed", bars(O, O, O, C)),
];

/// 정본 `open`: 변마다 바 하나가 열렸다.
const OPEN: [Frame; 4] = [
    frame_of("left sidebar open", bars(P, O, O, O)),
    frame_of("right sidebar open", bars(O, P, O, O)),
    frame_of("top bar open", bars(O, O, P, O)),
    frame_of("bottom bar open", bars(O, O, O, P)),
];

/// 정본 `bar-reopen-button-place-along-the-edge`의 Stage 프레임.
const PLACE: [Frame; 11] = [
    frame_of(
        "open — the collapse button stands in the sidebar's head",
        bars(P, O, O, O),
    ),
    frame_of("collapsed — the tab at that height", bars(C, O, O, O)),
    Frame {
        left: Button::None,
        ..frame_of(
            "no collapse button in the bar, collapsed by the shortcut — the top end",
            bars(C, O, O, O),
        )
    },
    frame_of(
        "the sidebar holds the top left corner beside the top bar",
        bars(P, O, P, O),
    ),
    frame_of(
        "collapsed — the top bar grows into the corner, and the tab moves down with the work area's edge",
        bars(C, O, P, O),
    ),
    Frame {
        left: Button::Foot,
        ..frame_of(
            "collapse button at the sidebar's foot, the bottom bar in the corner — held inside the edge's lower end",
            bars(C, O, O, P),
        )
    },
    Frame {
        right: Button::None,
        ..frame_of(
            "right sidebar and top bar collapsed — the corner inset keeps the two tabs apart",
            bars(O, C, C, O),
        )
    },
    Frame {
        left: Button::Foot,
        ..frame_of(
            "left sidebar (button at its foot) and bottom bar collapsed",
            bars(C, O, O, C),
        )
    },
    frame_of("all four collapsed", bars(C, C, C, C)),
    Frame {
        status: true,
        ..frame_of(
            "bottom bar collapsed, the status bar — the first cell shown (here the branch) starts after the tab (its end and space-xs), so it shows whole",
            bars(O, O, O, C),
        )
    },
    Frame {
        status: true,
        ..frame_of(
            "bottom bar open — the status bar, its first cell at its own place",
            bars(O, O, O, P),
        )
    },
];

/// 상태 바를 그리는 프레임의 표시 값(정본 `StatusBar surfaceId="s_01HX"`의 자리에 앱 표본 값).
fn status_data(theme: &Theme, aside: bool) -> tasty_ui_widgets::StatusBarData {
    tasty_ui_widgets::StatusBarData {
        branch: Some("main".into()),
        surface_id: Some(3),
        pane_id: Some(1),
        shell: Some("zsh".into()),
        grid: Some((80, 24)),
        theme_is_light: theme.is_light,
        palette_keys: "Ctrl+Shift+P".into(),
        lead_inset: aside.then(|| tasty_ui_widgets::bar_reopen_status_lead(theme)),
        ..Default::default()
    }
}

/// 정본 `WorkArea`: 탭 줄(활성 "zsh", "build")·터미널 바탕·위 구분선이 있는 상태 바. 상태 바 사각형을 돌려준다.
pub(crate) fn paint_work_area(ui: &egui::Ui, theme: &Theme, rect: egui::Rect) -> egui::Rect {
    let p = ui.painter();
    p.rect_filled(rect, 0.0, theme.surface_bed_focused().to_egui());
    let strip = egui::Rect::from_min_size(
        rect.min,
        egui::vec2(rect.width(), theme.tab_height().value()),
    );
    p.rect_filled(strip, 0.0, theme.surface_raised().to_egui());
    let tab = theme.tab_width.value();
    for (i, (label, active)) in [("zsh", true), ("build", false)].into_iter().enumerate() {
        let cell = egui::Rect::from_min_size(
            strip.min + egui::vec2(tab * i as f32, 0.0),
            egui::vec2(tab, strip.height()),
        )
        .intersect(strip);
        tab_cell(
            ui,
            theme,
            cell,
            CellCfg {
                label,
                active,
                terminal: true,
                ..CellCfg::BASE
            },
        );
    }
    let status = egui::Rect::from_min_max(
        egui::pos2(rect.left(), rect.bottom() - theme.status_bar_height.value()),
        rect.max,
    );
    p.rect_filled(status, 0.0, theme.bg_app().to_egui());
    p.rect_filled(
        egui::Rect::from_min_size(
            status.min,
            egui::vec2(status.width(), theme.border_width.value()),
        ),
        0.0,
        theme.separator.to_egui_premultiplied(),
    );
    status
}

/// 정본 `Bar`의 사이드바 열: 바탕 `bg-sidebar`, 작업 영역 쪽 구분선, 위아래 `space-md`·좌우 `space-sm` 안쪽 여백,
/// 머리나 발의 접기 버튼(sm, 행 끝), 캡션.
fn paint_side(ui: &mut egui::Ui, theme: &Theme, side: BaySide, rect: egui::Rect, button: Button) {
    ui.painter()
        .rect_filled(rect, 0.0, theme.bg_sidebar().to_egui());
    let inner = egui::Rect::from_min_max(
        rect.min + egui::vec2(theme.spacing_sm.value(), theme.spacing_md.value()),
        rect.max - egui::vec2(theme.spacing_sm.value(), theme.spacing_md.value()),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(rect);
    let end = egui::Layout::right_to_left(egui::Align::Min);
    if button == Button::Head {
        child.with_layout(end, |ui| collapse_button(ui, theme, side));
    }
    child.add_space(theme.spacing_sm.value());
    child.label(
        egui::RichText::new("Sidebar")
            .size(theme.font_size_caption.value())
            .color(theme.text_muted()),
    );
    if button == Button::Foot {
        child.with_layout(egui::Layout::bottom_up(egui::Align::Max), |ui| {
            collapse_button(ui, theme, side)
        });
    }
    paint_bay_separator(
        &ui.painter_at(rect),
        rect,
        WorkAreaSide::facing(side),
        egui::Stroke::new(
            theme.border_width.value(),
            theme.separator.to_egui_premultiplied(),
        ),
    );
}

/// 정본 `Bar`의 상·하 바: 공용 가로 바 뷰로 로고와, 항목이 Collapse 하나인 도구 모음.
fn paint_band(
    ui: &mut egui::Ui,
    theme: &Theme,
    side: BaySide,
    rect: egui::Rect,
    scope: &'static str,
) {
    let items = [band::collapse(side)];
    let summary = band::summary(NONE_UNREAD, false, false);
    drop(band::paint_band(
        ui,
        theme,
        rect,
        &Band {
            scope: SidebarScope(scope),
            bar: if side == BaySide::Top {
                "top"
            } else {
                "bottom"
            },
            side,
            slots: &[Slot::logo(), Slot::toolbar(&items)],
            summary: &summary,
            open_tools: None,
        },
    ));
}

/// 정본 `Frame`: 테두리 안에 열린 바와 작업 영역, 접힌 바의 탭. 네 변 사각형은 `solve`가 정한다. 사이드바 탭은
/// 접기 버튼이 섰던 높이(머리면 열린 바 위 끝 + `space-md`)를 작업 영역 위 끝에서 잰 자리다.
/// 작업 영역과 그린 탭의 (변, 사각형)을 돌려준다.
fn frame(
    ui: &mut egui::Ui,
    theme: &Theme,
    f: &Frame,
    scope: &'static str,
) -> (egui::Rect, Vec<(BarReopenEdge, egui::Rect)>) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(FRAME_W.value(), FRAME_H.value()),
        egui::Sense::hover(),
    );
    // 정본처럼 테두리 안쪽에 바와 작업 영역이 선다.
    let border = theme.border_width.value();
    let bounds = rect.shrink(border);
    ui.painter()
        .rect_filled(bounds, 0.0, theme.bg_app().to_egui());
    let layout = layout(f.bars, SIDES_OWN, SIDE_W, theme.band_height());
    let solved = solve_in(&layout, bounds);
    let work = to_rect(solved.center, bounds);
    let status = paint_work_area(ui, theme, work);
    if f.status {
        // 고정 표본이라 돌려받은 동작은 버린다. 하단바가 접혔을 때만 첫 칸을 탭 뒤로 민다.
        let aside = f.bars.bottom == Edge::Collapsed;
        let mut bar = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(status)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        drop(tasty_ui_widgets::draw_status_bar_view(
            &mut bar,
            theme,
            LogicalPx(status.width()),
            &status_data(theme, aside),
        ));
    }
    for side in SIDES {
        let Some(bay) = solved.bay(side) else {
            continue;
        };
        let bay = to_rect(bay, bounds);
        match side {
            BaySide::Left => paint_side(ui, theme, side, bay, f.left),
            BaySide::Right => paint_side(ui, theme, side, bay, f.right),
            BaySide::Top | BaySide::Bottom => paint_band(ui, theme, side, bay, scope),
        }
    }
    let mut tabs = Vec::new();
    for side in SIDES {
        if f.bars.get(side) != Edge::Collapsed {
            continue;
        }
        let button = match side {
            BaySide::Left => f.left,
            BaySide::Right => f.right,
            BaySide::Top | BaySide::Bottom => Button::None,
        };
        let along = match button {
            Button::Head => {
                sidebar_tab_along(&layout, bounds, side, work, theme.spacing_md.value())
            }
            Button::Foot => Some(work.height()),
            Button::None => None,
        };
        let edge = reopen_edge(side);
        let tab = bar_reopen_rect(theme, work, edge, along);
        paint_bar_reopen(ui, theme, tab, edge, BarReopenState::Rest);
        tabs.push((edge, tab));
    }
    ui.painter().rect_stroke(
        rect,
        theme.corner_radius.value(),
        egui::Stroke::new(border, theme.border_default().to_egui()),
        egui::StrokeKind::Inside,
    );
    (work, tabs)
}

/// 프레임 묶음 하나. 프레임마다 다른 바 scope를 준다.
fn frames(ui: &mut egui::Ui, theme: &Theme, list: &[Frame], scopes: &[&'static str]) {
    for (f, scope) in list.iter().zip(scopes) {
        spec::cluster(ui, theme, f.label, |ui| {
            drop(frame(ui, theme, f, scope));
        });
    }
}

const EDGE_SCOPES: [&str; 4] = [
    "gallery.bar_reopen.edges.0",
    "gallery.bar_reopen.edges.1",
    "gallery.bar_reopen.edges.2",
    "gallery.bar_reopen.edges.3",
];
const OPEN_SCOPES: [&str; 4] = [
    "gallery.bar_reopen.open.0",
    "gallery.bar_reopen.open.1",
    "gallery.bar_reopen.open.2",
    "gallery.bar_reopen.open.3",
];
const PLACE_SCOPES: [&str; 11] = [
    "gallery.bar_reopen.place.0",
    "gallery.bar_reopen.place.1",
    "gallery.bar_reopen.place.2",
    "gallery.bar_reopen.place.3",
    "gallery.bar_reopen.place.4",
    "gallery.bar_reopen.place.5",
    "gallery.bar_reopen.place.6",
    "gallery.bar_reopen.place.7",
    "gallery.bar_reopen.place.8",
    "gallery.bar_reopen.place.9",
    "gallery.bar_reopen.place.10",
];

/// 정본 `states`: 변마다 한 줄에 rest·hover·press. 탭 하나 크기의 자리에 그린다.
fn states(ui: &mut egui::Ui, theme: &Theme) {
    let length = theme.bar_reopen_length().value();
    let depth = theme.bar_reopen_depth().value();
    for side in SIDES {
        let edge = reopen_edge(side);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = theme.spacing_lg.value();
            for state in [
                BarReopenState::Rest,
                BarReopenState::Hover,
                BarReopenState::Press,
            ] {
                let size = match edge {
                    BarReopenEdge::Left | BarReopenEdge::Right => egui::vec2(depth, length),
                    BarReopenEdge::Top | BarReopenEdge::Bottom => egui::vec2(length, depth),
                };
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                paint_bar_reopen(ui, theme, rect, edge, state);
            }
        });
    }
}

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        frames(ui, theme, &EDGES, &EDGE_SCOPES);
        spec::cluster(ui, theme, "rest, hover and press on each edge", |ui| {
            states(ui, theme);
        });
    });
    // 정본 View `open`: 네 변의 바가 열린 모습. 상·하 바는 공용 가로 바 뷰다.
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        frames(ui, theme, &OPEN, &OPEN_SCOPES);
    });
    // 정본 `bar-reopen-button-place-along-the-edge`의 Stage: 변을 따라 탭이 서는 자리.
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        frames(ui, theme, &PLACE, &PLACE_SCOPES);
    });

    spec::meta(
        ui,
        theme,
        &[
            (
                "box",
                "bar-reopen-length 24 along the edge × bar-reopen-depth 16 out of it · 1px bar-reopen-border on the three sides off the edge · bar-reopen-radius on the two corners off the edge",
            ),
            (
                "glyph",
                "one chevron into the window, bar-reopen-icon-size 12, bar-reopen-fg in every state",
            ),
            (
                "place",
                "left · right: where the collapse button stood, held bar-reopen-edge-inset inside both ends · top: bar-reopen-corner-inset from the right end · bottom: bar-reopen-corner-inset from the left end",
            ),
            (
                "sidebar tab along the edge",
                "the collapse button's top, from the work area's top, held between the two insets; the top inset when the bar has no collapse button",
            ),
            (
                "layer",
                "over the tab strips, surfaces and status bar, under every popup layer",
            ),
            (
                "bottom bar tab and the status bar",
                "while the tab stands, the first cell the status bar shows (the branch; the remote cell on a remote mirror; outside a repo, the next cell) starts at the tab's end (bar-reopen-corner-inset + bar-reopen-length, inside the UI zoom) + space-xs; back at its own place when the bottom bar opens",
            ),
        ],
        &[
            TokenChip::new("bar-reopen-bg", "fill", theme.bar_reopen_bg().into()),
            TokenChip::new(
                "bar-reopen-border",
                "three sides",
                theme.bar_reopen_border().into(),
            ),
            TokenChip::new("bar-reopen-fg", "glyph", theme.bar_reopen_fg().into()),
        ],
    );
}

#[cfg(test)]
#[path = "tests/bar_reopen_tests.rs"]
mod tests;
