//! Layouts › Bars and widgets › `sidebar-width-steps-and-the-right-edge`. 정본 `layouts/bars.jsx`의 `SidebarWidthSpec`을
//! 옮긴다: 조작 Stage(변·폭 단계·UI 배율)와 세 View(`width-steps`, `right-edge`, `scale-by-step`).
//! 사이드바 안쪽은 본체와 같은 `tasty_sidebar::draw_full_sidebar_view`가 그리고, 구분선·열린 팝업·강제로 연 툴팁은
//! 표본이 그 위에 그린다. 본체 패널과 구분선의 경계 일치는 본체 시험이 본다.

use tasty_bay_layout::BaySide;
use tasty_settings::{AppearanceSettings, SIDEBAR_WIDTH_CHOICES, sidebar_width_for};
use tasty_sidebar::SidebarScope;
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    Button, ButtonVariant, ControlSize, IconButton, NotificationSummary, NotificationTone, Tooltip,
    TooltipPlacement, notification_summary,
};

use crate::catalog::components::{notification_panel, sidebar, sidebar_running_count};
use crate::catalog::popup_frame::{self, TitleButtons};
use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::i18n::t;

/// 정본 `SCALES`의 sm·md·lg. 값은 설정의 UI 배율 키에서 읽는다.
const SCALES: [&str; 3] = ["small", "medium", "large"];

/// 표본 창의 높이(정본 `Window` 기본 360, 고정 View 300).
const DEMO_H: LogicalPx = LogicalPx(360.0);
const VIEW_H: LogicalPx = LogicalPx(300.0);
/// 고정 View의 작업 영역 폭. 정본 `frameWidth`의 `step + 120`·`212 + 160`·`212 + 280`이다.
const STEP_WORK_W: LogicalPx = LogicalPx(120.0);
const RIGHT_WORK_W: LogicalPx = LogicalPx(160.0);
const POPUP_WORK_W: LogicalPx = LogicalPx(280.0);
/// 정본 `PopupFrame`이 줄여 그리는 알림 팝업(`size-240` × `size-200`)과 그 아래 끝의 높이(`size-80`).
const POPUP_W: LogicalPx = LogicalPx(240.0);
const POPUP_H: LogicalPx = LogicalPx(200.0);
const POPUP_BOTTOM: LogicalPx = LogicalPx(80.0);
/// 정본 `RightTip`의 작업 영역 폭(기본 200, 요약 300)·높이(`size-64`)와 요약 폭 196.
const TIP_WORK_W: LogicalPx = LogicalPx(200.0);
const TIP_SUMMARY_WORK_W: LogicalPx = LogicalPx(300.0);
const TIP_H: LogicalPx = LogicalPx(64.0);
const TIP_SUMMARY_W: LogicalPx = LogicalPx(196.0);

fn ui_zoom_for(key: &str) -> f32 {
    AppearanceSettings::ui_scale_factor_for(key)
}

fn caption(ui: &mut egui::Ui, theme: &Theme, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .monospace()
            .size(theme.font_size_micro.value())
            .color(theme.text_muted()),
    );
}

/// 그린 표본 창의 사각형들. 시험과 겹쳐 그리는 표본(팝업·툴팁)이 읽는다.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WindowRects {
    pub(crate) frame: egui::Rect,
    pub(crate) sidebar: egui::Rect,
}

/// 사이드바 하나와 작업 영역만 남긴 메인 창. 사이드바 폭은 `step`의 px이고, `scale`은 그 안쪽만 키운다.
pub(crate) fn window(
    ui: &mut egui::Ui,
    theme: &Theme,
    scope: SidebarScope,
    side: BaySide,
    step: &str,
    scale: &str,
    size: egui::Vec2,
) -> WindowRects {
    let border = theme.border_width.value();
    let (frame, _) = ui.allocate_exact_size(
        size + egui::vec2(border, border) * 2.0,
        egui::Sense::hover(),
    );
    let inner = frame.shrink(border);
    let width = sidebar_width_for(step).value();
    let (sidebar, work) = match side {
        BaySide::Right => {
            let left = inner.right() - width;
            (
                egui::Rect::from_min_max(egui::pos2(left, inner.top()), inner.max),
                egui::Rect::from_min_max(inner.min, egui::pos2(left, inner.bottom())),
            )
        }
        _ => {
            let right = inner.left() + width;
            (
                egui::Rect::from_min_max(inner.min, egui::pos2(right, inner.bottom())),
                egui::Rect::from_min_max(egui::pos2(right, inner.top()), inner.max),
            )
        }
    };
    let painter = ui.painter_at(frame);
    painter.rect_filled(work, 0.0, theme.surface_bed_focused().to_egui());
    painter.rect_filled(sidebar, 0.0, theme.bg_sidebar().to_egui());
    let zoomed = sidebar::with_zoom(theme, theme.ui_zoom * ui_zoom_for(scale));
    let workspaces = sidebar::flat_entries();
    drop(sidebar::sidebar_contents(
        ui,
        &zoomed,
        scope,
        side,
        sidebar,
        &workspaces,
        None,
    ));
    // 구분선 중심은 작업 영역과 만나는 변에서 선 굵기의 절반만큼 사이드바 안쪽이다.
    let half = border / 2.0;
    let separator_x = match side {
        BaySide::Right => sidebar.left() + half,
        _ => sidebar.right() - half,
    };
    painter.vline(
        separator_x,
        sidebar.y_range(),
        egui::Stroke::new(border, theme.separator.to_egui_premultiplied()),
    );
    painter.rect_stroke(
        frame,
        0.0,
        egui::Stroke::new(border, theme.border_frame().to_egui()),
        egui::StrokeKind::Inside,
    );
    WindowRects { frame, sidebar }
}

/// 조작 Stage의 선택값. 정본 `WidthDemo`처럼 변·폭 단계·UI 배율을 고른다.
#[derive(Clone, Copy)]
struct Demo {
    side: BaySide,
    step: &'static str,
    scale: &'static str,
}

impl Default for Demo {
    fn default() -> Self {
        Self {
            side: BaySide::Left,
            step: "medium",
            scale: "medium",
        }
    }
}

fn choice<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    theme: &Theme,
    label: &str,
    value: &mut T,
    options: &[(T, String)],
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme.spacing_xs.value();
        caption(ui, theme, label);
        for (key, text) in options {
            let variant = if *value == *key {
                ButtonVariant::Primary
            } else {
                ButtonVariant::Secondary
            };
            if Button::new(text)
                .variant(variant)
                .size(ControlSize::Sm)
                .show(ui, theme)
                .clicked()
            {
                *value = *key;
            }
        }
    });
}

fn width_demo(ui: &mut egui::Ui, theme: &Theme) {
    let key = egui::Id::new("gallery.bars.width_demo");
    let mut demo = ui.data(|d| d.get_temp::<Demo>(key)).unwrap_or_default();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = theme.spacing_lg.value();
        choice(
            ui,
            theme,
            "edge",
            &mut demo.side,
            &[
                (BaySide::Left, "Left".into()),
                (BaySide::Right, "Right".into()),
            ],
        );
        let steps: Vec<(&'static str, String)> = SIDEBAR_WIDTH_CHOICES
            .iter()
            .map(|s| {
                let mut name = s.to_string();
                name[..1].make_ascii_uppercase();
                (*s, format!("{name} {}", sidebar_width_for(s).value()))
            })
            .collect();
        choice(ui, theme, "width", &mut demo.step, &steps);
        let scales: Vec<(&'static str, String)> = SCALES
            .iter()
            .map(|s| (*s, format!("{}×", ui_zoom_for(s))))
            .collect();
        choice(ui, theme, "UI scale", &mut demo.scale, &scales);
    });
    ui.data_mut(|d| d.insert_temp(key, demo));
    let side = if demo.side == BaySide::Right {
        "right"
    } else {
        "left"
    };
    let width = sidebar_width_for(demo.step).value();
    caption(
        ui,
        theme,
        &format!(
            "{side} sidebar · {} {width}px · UI scale {}",
            demo.step,
            ui_zoom_for(demo.scale)
        ),
    );
    let frame_w =
        (ui.available_width() - 2.0 * theme.border_width.value()).max(width + STEP_WORK_W.value());
    window(
        ui,
        theme,
        SidebarScope("gallery.bars.demo"),
        demo.side,
        demo.step,
        demo.scale,
        egui::vec2(frame_w, DEMO_H.value()),
    );
}

/// 세 단계를 배율 1, 왼쪽 변에서 그린다.
fn width_steps(ui: &mut egui::Ui, theme: &Theme) {
    const SCOPES: [&str; 3] = [
        "gallery.bars.steps.narrow",
        "gallery.bars.steps.medium",
        "gallery.bars.steps.wide",
    ];
    for (step, scope) in SIDEBAR_WIDTH_CHOICES.iter().zip(SCOPES) {
        let width = sidebar_width_for(step).value();
        spec::cluster(ui, theme, &format!("{step} · {width}px"), |ui| {
            window(
                ui,
                theme,
                SidebarScope(scope),
                BaySide::Left,
                step,
                "medium",
                egui::vec2(width + STEP_WORK_W.value(), VIEW_H.value()),
            );
        });
    }
}

/// 오른쪽 변의 작은 창에 항목 하나를 두고 툴팁을 항목 왼쪽(작업 영역 쪽)에 열어 둔다.
fn right_tip(
    ui: &mut egui::Ui,
    theme: &Theme,
    label: &str,
    tip: &str,
    work_w: f32,
    item: impl FnOnce(&mut egui::Ui) -> egui::Rect,
) {
    spec::cluster(ui, theme, label, |ui| {
        let border = theme.border_width.value();
        let width = theme.sidebar_width_medium().value();
        let (frame, _) = ui.allocate_exact_size(
            egui::vec2(width + work_w, TIP_H.value()) + egui::vec2(border, border) * 2.0,
            egui::Sense::hover(),
        );
        let inner = frame.shrink(border);
        let bar =
            egui::Rect::from_min_max(egui::pos2(inner.right() - width, inner.top()), inner.max);
        let work = egui::Rect::from_min_max(inner.min, egui::pos2(bar.left(), inner.bottom()));
        let painter = ui.painter_at(frame);
        painter.rect_filled(work, 0.0, theme.surface_bed_focused().to_egui());
        painter.rect_filled(bar, 0.0, theme.bg_sidebar().to_egui());
        painter.vline(
            bar.left() + border / 2.0,
            bar.y_range(),
            egui::Stroke::new(border, theme.separator.to_egui_premultiplied()),
        );
        painter.rect_stroke(
            frame,
            0.0,
            egui::Stroke::new(border, theme.border_frame().to_egui()),
            egui::StrokeKind::Inside,
        );
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(bar.shrink2(egui::vec2(theme.spacing_xs.value(), 0.0)))
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        let anchor = item(&mut child);
        // 버블은 스크롤과 무관한 전경 Area라, 예제가 화면 밖일 때 그리면 화면 가장자리로 끌려온다.
        if ui.clip_rect().contains_rect(anchor) {
            Tooltip::new(tip)
                .id_source(("gallery.bars.right_tip", label))
                .placement(TooltipPlacement::Left)
                .show(ui, theme, anchor);
        }
    });
}

/// 오른쪽 변: 구분선은 왼쪽, 알림 팝업과 툴팁은 왼쪽(작업 영역 쪽)에 열린다.
fn right_edge(ui: &mut egui::Ui, theme: &Theme) {
    let width = theme.sidebar_width_medium().value();
    spec::cluster(ui, theme, "right sidebar · medium", |ui| {
        window(
            ui,
            theme,
            SidebarScope("gallery.bars.right"),
            BaySide::Right,
            "medium",
            "medium",
            egui::vec2(width + RIGHT_WORK_W.value(), VIEW_H.value()),
        );
    });
    spec::cluster(
        ui,
        theme,
        "right sidebar · the notifications popup opens on its left",
        |ui| {
            let rects = window(
                ui,
                theme,
                SidebarScope("gallery.bars.right_popup"),
                BaySide::Right,
                "medium",
                "medium",
                egui::vec2(width + POPUP_WORK_W.value(), VIEW_H.value()),
            );
            let right = rects.sidebar.left() - theme.spacing_xs.value();
            let bottom = rects.frame.bottom() - theme.border_width.value() - POPUP_BOTTOM.value();
            let at = egui::Rect::from_min_max(
                egui::pos2(right - POPUP_W.value(), bottom - POPUP_H.value()),
                egui::pos2(right, bottom),
            );
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(at)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            child.set_clip_rect(at.intersect(ui.clip_rect()));
            popup_frame::draw_panel(
                &mut child,
                theme,
                t("notification_panel.window_title"),
                POPUP_W,
                POPUP_H,
                TitleButtons::FULLSCREEN_AND_CLOSE,
                |ui| notification_panel::content(ui, theme, false, false),
            );
        },
    );
    right_tip(
        ui,
        theme,
        "right sidebar · Collapse's tooltip opens toward the work area (to its left)",
        t("sidebar.collapse_button"),
        TIP_WORK_W.value(),
        |ui| {
            IconButton::new()
                .size(ControlSize::Sm)
                .show(ui, theme, &|ui, rect, c| {
                    tasty_icons::CHEVRONS_RIGHT
                        .image(rect.height(), c)
                        .paint_at(ui, rect)
                })
                .rect
        },
    );
    let summary = NotificationSummary {
        counts: [2, 1, 14],
        label: t("notification_panel.window_title"),
        tooltip: "Unread notifications by level",
        level_labels: [
            t("notification_panel.errors"),
            t("notification_panel.warnings"),
            t("notification_panel.info"),
        ],
        latest: Some((NotificationTone::Error, "Build failed: tasty-core", "2m")),
        open: false,
    };
    right_tip(
        ui,
        theme,
        "right sidebar · the notifications summary's tooltip opens to its left",
        summary.tooltip,
        TIP_SUMMARY_WORK_W.value(),
        |ui| {
            ui.allocate_ui(egui::vec2(TIP_SUMMARY_W.value(), TIP_H.value()), |ui| {
                ui.set_width(TIP_SUMMARY_W.value());
                notification_summary(ui, theme, &summary).rect
            })
            .inner
        },
    );
}

/// 배율 셋 × 단계 셋. 열마다 자리가 가장 모자란 네 행을 그린다. 폭은 단계 px이고 배율은 안쪽만 키운다.
fn scale_by_step(ui: &mut egui::Ui, theme: &Theme) {
    egui::Grid::new("gallery.bars.scale_by_step")
        .spacing(egui::vec2(
            theme.spacing_lg.value(),
            theme.spacing_lg.value(),
        ))
        .show(ui, |ui| {
            for scale in SCALES {
                let th = sidebar::with_zoom(theme, theme.ui_zoom * ui_zoom_for(scale));
                for step in SIDEBAR_WIDTH_CHOICES {
                    let width = sidebar_width_for(step).value();
                    ui.vertical(|ui| {
                        caption(
                            ui,
                            theme,
                            &format!("{step} {width}px · UI scale {}", ui_zoom_for(scale)),
                        );
                        egui::Frame::new()
                            .stroke(egui::Stroke::new(
                                theme.border_width.value(),
                                theme.separator.to_egui_premultiplied(),
                            ))
                            .show(ui, |ui| {
                                sidebar_running_count::least_room_rows(ui, &th, width);
                            });
                    });
                }
                ui.end_row();
            }
        });
}

fn view(ui: &mut egui::Ui, theme: &Theme, name: &str, body: impl FnOnce(&mut egui::Ui)) {
    // 안에 묶음이 여럿이라 줄바꿈 줄 밖(세로 stage)에서 본문 칸 폭으로 줄을 바꾸는 column_cluster로 감싼다.
    spec::stage(ui, theme, StageVariant::Column, |ui| {
        spec::column_cluster(ui, theme, name, body);
    });
}

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Solo, |ui| width_demo(ui, theme));
    view(
        ui,
        theme,
        "width-steps · the three steps at UI scale 1, left edge",
        |ui| width_steps(ui, theme),
    );
    view(
        ui,
        theme,
        "right-edge · separator on the left, popups open to the left",
        |ui| right_edge(ui, theme),
    );
    view(
        ui,
        theme,
        "scale-by-step · every UI scale in every width step: the rows that have least room",
        |ui| scale_by_step(ui, theme),
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "steps",
                "narrow 176 · medium 212 (default) · wide 256, per sidebar",
            ),
            (
                "UI scale",
                "zooms what is inside; the width stays the step's pixels",
            ),
            (
                "right edge",
                "separator on the left · same content order · Collapse glyph chevronsRight",
            ),
            (
                "popups from a right sidebar",
                "toward the work area: notifications popup on the left, Tools menu right-aligned with its button, tooltips on the item's left",
            ),
            (
                "separator",
                "separator, border-width, on the edge that meets the work area",
            ),
        ],
        &[
            TokenChip::without_color("sidebar-width-narrow", "176"),
            TokenChip::without_color("sidebar-width-medium", "212 · default"),
            TokenChip::without_color("sidebar-width-wide", "256"),
            TokenChip::new(
                "separator",
                "the 1px line toward the work area",
                theme.separator.to_egui_premultiplied(),
            ),
        ],
    );
    spec::do_(
        ui,
        theme,
        "Do let the name ellipsize when the scale and the step leave little room. The count, the badges and the remote line keep their size, as at every width.",
    );
    spec::dont(
        ui,
        theme,
        "Don't scale the sidebar's width with the UI scale, and don't mirror the contents of a right sidebar: only its separator, its Collapse glyph and the side its popups open on follow the edge.",
    );
}

#[cfg(test)]
#[path = "layouts_bars_tests.rs"]
mod tests;
