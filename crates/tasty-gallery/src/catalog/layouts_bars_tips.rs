//! Layouts › Bars and widgets › `sidebar-width-steps-and-the-right-edge`의 툴팁·팝업 View. 정본 `layouts/bars.jsx`의
//! `EdgeTip`·`MarkTip`과 View `tooltip-sides`·`popup-in-a-narrow-window`를 옮긴다. `right-edge`의 툴팁 두 장도
//! 여기의 [`edge_tip`]으로 그린다.
//!
//! 툴팁은 강제로 연 모양이다. 사이드바 항목의 툴팁은 작업 영역 쪽(왼쪽 변이면 오른쪽, 오른쪽 변이면 왼쪽)에,
//! 행 안 작은 표시의 툴팁은 표시 위에 끝을 맞춰 연다. 좁은 창의 팝업 자리는 본체와 같은
//! `tasty_sidebar::keep_in_room`이 정한다.

use tasty_bay_layout::BaySide;
use tasty_sidebar::{SidebarScope, WorkAreaSide, keep_in_room, paint_bay_separator};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    ControlSize, IconButton, NotificationSummary, RowState, Tooltip, attach_refusal_mark,
    notification_summary, paint_running_count,
};

use crate::catalog::components::chrome::notification_panel;
use crate::catalog::components::chrome::sidebar::{self, WsRowSpec};
use crate::catalog::layouts_bars::{WindowRects, window};
use crate::catalog::layouts_bars_band::{self as band, frame_stroke};
use crate::catalog::popup_frame::{self, TitleButtons};
use crate::catalog::spec;
use crate::i18n::{t, t_count};

/// 정본 `EdgeTip`의 작업 영역 폭(기본 200, 넓은 칸 300)·높이(`size-64`, 행 칸 `size-80`)와 요약 폭 196.
pub(crate) const TIP_WORK_W: LogicalPx = LogicalPx(200.0);
pub(crate) const TIP_WIDE_WORK_W: LogicalPx = LogicalPx(300.0);
pub(crate) const TIP_H: LogicalPx = LogicalPx(64.0);
const TIP_ROW_H: LogicalPx = LogicalPx(80.0);
const TIP_SUMMARY_W: LogicalPx = LogicalPx(196.0);
/// 정본 `MarkTip`의 작업 영역 폭(`212 + 160`의 160)과 높이(`size-80`).
const MARK_WORK_W: LogicalPx = LogicalPx(160.0);
const MARK_H: LogicalPx = LogicalPx(80.0);
/// 정본 `popup-in-a-narrow-window`: 창 640 × 400, 알림 팝업 높이 `size-240`, 아래 끝 `size-80`.
const NARROW_W: LogicalPx = LogicalPx(640.0);
const NARROW_H: LogicalPx = LogicalPx(400.0);
const NARROW_POPUP_H: LogicalPx = LogicalPx(240.0);
const NARROW_POPUP_BOTTOM: LogicalPx = LogicalPx(80.0);

const NARROW_LABEL: &str = "640 window · right sidebar wide 256 · UI scale 1.2 · the notifications popup (352 × 1.2 = 422.4) is wider than the work area (384); pulled in from the window's left edge, it lies over the sidebar";

/// 정본 표본 워크스페이스 행의 이름.
const ROW_NAME: &str = "build-farm";
/// 정본 `MarkTip`의 원격 경고 표시 툴팁.
const REMOTE_WARN_TIP: &str = "Remote not connected";

/// 항목을 바 끝에 둘지(`End`, 정본 align end), 바 폭을 채울지(`Stretch`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Align {
    End,
    Stretch,
}

/// 강제로 연 툴팁의 글. 둘째 줄은 `text-muted`다.
#[derive(Clone, Copy)]
pub(crate) struct TipText<'a> {
    pub(crate) text: &'a str,
    pub(crate) second: Option<&'a str>,
}

/// 정본 `EdgeTip`: `side` 변의 사이드바(폭 medium)와 작업 영역만 남긴 작은 창. 항목 하나를 두고 툴팁을 작업
/// 영역 쪽에 열어 둔다. `item`은 바 사각형 안의 자식 UI와 바 사각형을 받아 앵커 사각형을 돌려준다.
#[allow(clippy::too_many_arguments)] // 이유: 정본 EdgeTip의 속성 하나당 인자 하나 — 호출부가 정본 표본과 한 줄씩 맞는다
pub(crate) fn edge_tip(
    ui: &mut egui::Ui,
    theme: &Theme,
    side: BaySide,
    label: &str,
    tip: TipText<'_>,
    work_w: LogicalPx,
    align: Align,
    height: LogicalPx,
    item: impl FnOnce(&mut egui::Ui, egui::Rect) -> egui::Rect,
) {
    spec::cluster(ui, theme, label, |ui| {
        let border = theme.border_width.value();
        let width = theme.sidebar_width_medium().value();
        let (frame, _) = ui.allocate_exact_size(
            egui::vec2(width + work_w.value(), height.value()) + egui::vec2(border, border) * 2.0,
            egui::Sense::hover(),
        );
        let inner = frame.shrink(border);
        let (bar, work) = if side == BaySide::Right {
            let left = inner.right() - width;
            (
                egui::Rect::from_min_max(egui::pos2(left, inner.top()), inner.max),
                egui::Rect::from_min_max(inner.min, egui::pos2(left, inner.bottom())),
            )
        } else {
            let right = inner.left() + width;
            (
                egui::Rect::from_min_max(inner.min, egui::pos2(right, inner.bottom())),
                egui::Rect::from_min_max(egui::pos2(right, inner.top()), inner.max),
            )
        };
        let painter = ui.painter_at(frame);
        painter.rect_filled(work, 0.0, theme.surface_bed_focused().to_egui());
        painter.rect_filled(bar, 0.0, theme.bg_sidebar().to_egui());
        paint_bay_separator(
            &painter,
            bar,
            WorkAreaSide::facing(side),
            egui::Stroke::new(border, theme.separator.to_egui_premultiplied()),
        );
        frame_stroke(ui, theme, frame);
        let room = match align {
            Align::End => bar.shrink2(egui::vec2(theme.spacing_xs.value(), 0.0)),
            Align::Stretch => bar,
        };
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("gallery.bars.edge_tip", label))
                .max_rect(room)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        let anchor = item(&mut child, bar);
        // 버블은 스크롤과 무관한 전경 Area라, 예제가 화면 밖일 때 그리면 화면 가장자리로 끌려온다.
        if ui.clip_rect().contains_rect(anchor) {
            let mut bubble = Tooltip::new(tip.text)
                .id_source(("gallery.bars.edge_tip", label))
                .placement(WorkAreaSide::facing(side).tooltip_placement());
            if let Some(line) = tip.second {
                bubble = bubble.second_line(line);
            }
            bubble.show(ui, theme, anchor);
        }
    });
}

/// 정본 `MarkTip`: 오른쪽 사이드바가 창 오른쪽 끝에 서고, 행 안 작은 표시(`mark`) 하나가 바 오른쪽 아래에 선다.
/// 툴팁은 표시 위에 열고 끝을 표시 끝에 맞춘다(창 안에 머문다). `mark`는 바 안쪽 사각형을 받아 앵커를 돌려준다.
fn mark_tip(
    ui: &mut egui::Ui,
    theme: &Theme,
    label: &str,
    tip: &str,
    mark: impl FnOnce(&mut egui::Ui, egui::Rect) -> egui::Rect,
) {
    spec::cluster(ui, theme, label, |ui| {
        let border = theme.border_width.value();
        let width = theme.sidebar_width_medium().value();
        let (frame, _) = ui.allocate_exact_size(
            egui::vec2(width + MARK_WORK_W.value(), MARK_H.value())
                + egui::vec2(border, border) * 2.0,
            egui::Sense::hover(),
        );
        let inner = frame.shrink(border);
        let bar =
            egui::Rect::from_min_max(egui::pos2(inner.right() - width, inner.top()), inner.max);
        let work = egui::Rect::from_min_max(inner.min, egui::pos2(bar.left(), inner.bottom()));
        let painter = ui.painter_at(frame);
        painter.rect_filled(work, 0.0, theme.surface_bed_focused().to_egui());
        painter.rect_filled(bar, 0.0, theme.bg_sidebar().to_egui());
        paint_bay_separator(
            &painter,
            bar,
            WorkAreaSide::Left,
            egui::Stroke::new(border, theme.separator.to_egui_premultiplied()),
        );
        frame_stroke(ui, theme, frame);
        let anchor = mark(ui, bar.shrink(theme.spacing_sm.value()));
        if ui.clip_rect().contains_rect(anchor) {
            Tooltip::new(tip)
                .id_source(("gallery.bars.mark_tip", label))
                .above_end(ui.ctx(), theme, anchor)
                .show(ui, theme, anchor);
        }
    });
}

/// 정본 `NOTIFS`: 수와 최신 알림.
fn notifications_summary() -> NotificationSummary<'static> {
    band::summary(band::COUNTS, true, false)
}

/// 사이드바 머리의 Collapse(sm IconButton). 글리프는 바가 접히는 변을 가리킨다.
pub(crate) fn collapse_button(ui: &mut egui::Ui, theme: &Theme, side: BaySide) -> egui::Rect {
    let glyph = WorkAreaSide::facing(side).collapse_glyph();
    IconButton::new()
        .size(ControlSize::Sm)
        .show(ui, theme, &|ui, rect, c| {
            glyph.image(rect.height(), c).paint_at(ui, rect)
        })
        .rect
}

/// 폭 196의 알림 요약(정본 `NotificationSummary edge={false}` 자리).
pub(crate) fn summary_item(ui: &mut egui::Ui, theme: &Theme) -> egui::Rect {
    let summary = notifications_summary();
    ui.allocate_ui(egui::vec2(TIP_SUMMARY_W.value(), TIP_H.value()), |ui| {
        ui.set_width(TIP_SUMMARY_W.value());
        notification_summary(ui, theme, &summary).rect
    })
    .inner
}

/// 바 폭을 채우는 워크스페이스 행 하나(정본 `WorkspaceRow` build-farm, idle). 구분선 폭만큼 작업 영역 쪽을 비운다.
fn workspace_row(ui: &mut egui::Ui, theme: &Theme, side: BaySide, bar: egui::Rect) -> egui::Rect {
    let border = theme.border_width.value();
    let (left, right) = if side == BaySide::Right {
        (bar.left() + border, bar.right())
    } else {
        (bar.left(), bar.right() - border)
    };
    let h = theme.item_height_interactive.value();
    let card = egui::Rect::from_min_max(
        egui::pos2(left, bar.center().y - h / 2.0),
        egui::pos2(right, bar.center().y + h / 2.0),
    );
    sidebar::paint_ws_row(
        ui,
        theme,
        card,
        &WsRowSpec {
            name: ROW_NAME,
            badge: None,
            state: RowState::Rest,
            running: 0,
            attached: false,
            mirror: false,
            subtitle: None,
            description: None,
            loading: false,
            keycap: None,
            boxes: false,
        },
    );
    card
}

/// 툴팁 방향: 사이드바 항목은 두 변 모두 작업 영역 쪽, 행 안 작은 표시는 표시 위.
pub(crate) fn tooltip_sides(ui: &mut egui::Ui, theme: &Theme) {
    let summary_tip = notifications_summary().tooltip;
    let collapse = TipText {
        text: t("sidebar.collapse_button"),
        second: None,
    };
    edge_tip(
        ui,
        theme,
        BaySide::Left,
        "left sidebar · Collapse's tooltip opens toward the work area (to its right)",
        collapse,
        TIP_WORK_W,
        Align::End,
        TIP_H,
        |ui, _| collapse_button(ui, theme, BaySide::Left),
    );
    edge_tip(
        ui,
        theme,
        BaySide::Left,
        "left sidebar · the notifications summary's tooltip opens to its right",
        TipText {
            text: summary_tip,
            second: None,
        },
        TIP_WIDE_WORK_W,
        Align::End,
        TIP_H,
        |ui, _| summary_item(ui, theme),
    );
    let row_tip = TipText {
        text: ROW_NAME,
        second: Some(t("loading.remote_attach")),
    };
    edge_tip(
        ui,
        theme,
        BaySide::Left,
        "left sidebar · a workspace row's tooltip, with the loading line it gains while the row loads, opens to its right",
        row_tip,
        TIP_WIDE_WORK_W,
        Align::Stretch,
        TIP_ROW_H,
        |ui, bar| workspace_row(ui, theme, BaySide::Left, bar),
    );
    edge_tip(
        ui,
        theme,
        BaySide::Right,
        "right sidebar · the same row tooltip opens to its left",
        row_tip,
        TIP_WIDE_WORK_W,
        Align::Stretch,
        TIP_ROW_H,
        |ui, bar| workspace_row(ui, theme, BaySide::Right, bar),
    );
    let running = t_count("sidebar.running_surfaces_tooltip", 3, &["3"]);
    mark_tip(
        ui,
        theme,
        "right sidebar · the running count's tooltip opens above the number, as on the left, kept inside the window",
        &running,
        |ui, room| {
            let size = egui::vec2(
                theme.workspace_running_count_min_width().value(),
                theme.font_size_body.value() * theme.line_height_ui,
            );
            let line = egui::Rect::from_min_size(room.max - size, size);
            paint_running_count(ui.painter(), theme, line, 3, theme.text_muted());
            line
        },
    );
    mark_tip(
        ui,
        theme,
        "right sidebar · the remote warning mark's tooltip opens above the mark, as on the left, kept inside the window",
        REMOTE_WARN_TIP,
        |ui, room| {
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("gallery.bars.remote_warn_mark")
                    .max_rect(room)
                    .layout(egui::Layout::right_to_left(egui::Align::Max)),
            );
            attach_refusal_mark(&mut child, theme, REMOTE_WARN_TIP).rect
        },
    );
}

/// 작업 영역보다 넓은 팝업: 작업 영역 쪽에 놓은 뒤 창 안에 둔다. 제 크기를 지키고 연 바 위에 놓인다.
pub(crate) fn popup_in_a_narrow_window(ui: &mut egui::Ui, theme: &Theme) {
    let zoom = crate::catalog::layouts_bars::ui_zoom_for("large");
    let th = sidebar::with_zoom(theme, theme.ui_zoom * zoom);
    let popup_w = th.notifications_popup_width().value();
    let popup_h = (NARROW_POPUP_H.value() * th.ui_zoom).round();
    spec::cluster(ui, theme, NARROW_LABEL, |ui| {
        let WindowRects { frame, sidebar } = window(
            ui,
            theme,
            SidebarScope("gallery.bars.narrow_popup"),
            BaySide::Right,
            "wide",
            "large",
            egui::vec2(NARROW_W.value(), NARROW_H.value()),
        );
        let room = frame.shrink(theme.border_width.value());
        let at = narrow_popup_rect(theme, room, sidebar, egui::vec2(popup_w, popup_h));
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("gallery.bars.narrow_popup")
                .max_rect(at)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        child.set_clip_rect(at.intersect(ui.clip_rect()));
        popup_frame::draw_panel(
            &mut child,
            &th,
            t("notification_panel.window_title"),
            LogicalPx(at.width()),
            LogicalPx(at.height()),
            TitleButtons::FULLSCREEN_AND_CLOSE,
            |ui| notification_panel::content(ui, &th, false, false),
        );
    });
}

/// 좁은 창의 알림 팝업 자리. 오른쪽 사이드바의 팝업처럼 바 왼쪽에 `space-xs`를 두고 놓은 뒤 창(`room`) 안에 둔다.
pub(crate) fn narrow_popup_rect(
    theme: &Theme,
    room: egui::Rect,
    sidebar: egui::Rect,
    size: egui::Vec2,
) -> egui::Rect {
    let right = sidebar.left() - theme.spacing_xs.value();
    let bottom = room.bottom() - NARROW_POPUP_BOTTOM.value();
    keep_in_room(egui::pos2(right - size.x, bottom - size.y), size, room)
}

#[cfg(test)]
#[path = "tests/layouts_bars_tips_tests.rs"]
mod tests;
