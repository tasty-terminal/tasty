//! 접힌 바를 다시 여는 탭. 본체와 같은 `tasty_ui_widgets::bar_reopen_rect`·`paint_bar_reopen`으로 그린다.
//! 정본 표본 `bar-reopen-button-one-tab-on-each-edge`의 `edges`(변마다 작업 영역 프레임 하나)와 `states`(네 변의
//! rest·hover·press)를 옮긴다. 작업 영역은 정본 `WorkArea`처럼 탭 줄·터미널 바탕·상태 바다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{BarReopenEdge, BarReopenState, bar_reopen_rect, paint_bar_reopen};

use crate::catalog::components::tab_bar::{CellCfg, tab_cell};
use crate::catalog::spec::{self, StageVariant, TokenChip};

/// 정본 `Frame`의 폭·높이(`size-288` × `size-180`).
const FRAME_W: LogicalPx = LogicalPx(288.0);
const FRAME_H: LogicalPx = LogicalPx(180.0);

const EDGES: [(BarReopenEdge, &str); 4] = [
    (BarReopenEdge::Left, "left sidebar collapsed"),
    (BarReopenEdge::Right, "right sidebar collapsed"),
    (BarReopenEdge::Top, "top bar collapsed"),
    (BarReopenEdge::Bottom, "bottom bar collapsed"),
];

/// 정본 `WorkArea`: 탭 줄(활성 "zsh", "build")·터미널 바탕·위 구분선이 있는 상태 바.
fn paint_work_area(ui: &egui::Ui, theme: &Theme, rect: egui::Rect) {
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
}

/// 바가 모두 접힌 작은 메인 창 하나에 `edge`의 탭을 그린다. 사이드바 탭은 머리의 접기 버튼 높이(`space-md`)에 선다.
fn frame(ui: &mut egui::Ui, theme: &Theme, edge: BarReopenEdge) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(FRAME_W.value(), FRAME_H.value()),
        egui::Sense::hover(),
    );
    // 정본처럼 테두리 안쪽이 작업 영역이다. 탭 줄·터미널·상태 바와 탭이 같은 안쪽 사각형을 기준으로 선다.
    let border = theme.border_width.value();
    ui.painter().rect_stroke(
        rect,
        theme.corner_radius.value(),
        egui::Stroke::new(border, theme.border_default().to_egui()),
        egui::StrokeKind::Inside,
    );
    let work = rect.shrink(border);
    paint_work_area(ui, theme, work);
    let along = matches!(edge, BarReopenEdge::Left | BarReopenEdge::Right)
        .then_some(theme.spacing_md.value());
    let tab = bar_reopen_rect(theme, work, edge, along);
    paint_bar_reopen(ui, theme, tab, edge, BarReopenState::Rest);
}

/// 정본 `states`: 변마다 한 줄에 rest·hover·press. 탭 하나 크기의 자리에 그린다.
fn states(ui: &mut egui::Ui, theme: &Theme) {
    let length = theme.bar_reopen_length().value();
    let depth = theme.bar_reopen_depth().value();
    for (edge, _) in EDGES {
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
        for (edge, label) in EDGES {
            spec::cluster(ui, theme, label, |ui| frame(ui, theme, edge));
        }
        spec::cluster(ui, theme, "rest, hover and press on each edge", |ui| {
            states(ui, theme);
        });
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
                "layer",
                "over the tab strips, surfaces and status bar, under every popup layer",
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
