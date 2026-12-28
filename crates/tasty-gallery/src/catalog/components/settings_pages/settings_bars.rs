//! Overlays · Windows › Settings › `settings-bars-edit-the-layout`. 정본 `overlays-windows/settings-bars.jsx`의
//! `BarsSpec`(Stage와 View)을 옮긴다. 섹션은 본체 설정 창과 같은 공용 그리기(`tasty_sidebar::bars_editor`)로 그린다.
//!
//! 정본 표본 데이터(`FOUR`·`OFF_KEPT`의 위 바 플러그인 위젯 `k8s-lens`, Add widget의 `k8s-lens`)는 앱에 없는 플러그인
//! 위젯이다. 공용 그리기에 표본 데이터로 주어 정본 그대로 그리고, View 라벨에 표본임을 적는다. View는
//! 툴바에서 고른 테마로 그린다.

use tasty_settings::{BarCorner, BarEdge, BarsSettings, LengthChoice, WidgetKind, WidgetLength};
use tasty_sidebar::bars_editor::{
    BarsAction, BarsFrame, BarsPaneProps, BarsPaneState, BarsView, EdgeView, FrameFocus, RowWidget,
    ToolbarsAction, ToolbarsFrame, ToolbarsPaneProps, ToolbarsPaneState, ToolbarsView, WidgetView,
    draw_bars_pane, draw_toolbars_pane,
};
use tasty_type_appearance::theme::Theme;

use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::i18n::t_lang_key;

/// 정본 `PLUGIN_WIDGETS`: Add widget에 함께 보이는 플러그인 위젯 표본.
const PLUGIN_WIDGETS: [&str; 1] = ["k8s-lens"];

fn app(kind: WidgetKind, n: Option<i32>, length: WidgetLength) -> WidgetView {
    WidgetView {
        widget: RowWidget::App { kind, n },
        length,
    }
}

fn edge(on: bool, width: &str, widgets: Vec<WidgetView>) -> EdgeView {
    EdgeView {
        on,
        width: width.to_string(),
        widgets,
    }
}

/// 정본 `DEFAULT_BARS`: 왼쪽 사이드바만.
fn default_view() -> BarsView {
    BarsView::from_settings(&BarsSettings::default())
}

/// 정본 `FOUR`: 네 바가 모두 켜졌고 모서리가 섞였다. 위 바에 플러그인 위젯 표본.
fn four() -> BarsView {
    BarsView {
        edges: [
            edge(
                true,
                "medium",
                vec![
                    app(WidgetKind::Logo, None, WidgetLength::Px(40)),
                    app(WidgetKind::Workspaces, None, WidgetLength::Fill),
                    app(WidgetKind::Notifications, None, WidgetLength::Px(60)),
                ],
            ),
            edge(
                true,
                "",
                vec![
                    app(WidgetKind::Toolbar, Some(1), WidgetLength::Px(376)),
                    WidgetView {
                        widget: RowWidget::Plugin {
                            id: "k8s-lens".to_string(),
                        },
                        length: WidgetLength::Px(200),
                    },
                ],
            ),
            edge(
                true,
                "narrow",
                vec![app(WidgetKind::Toolbar, Some(2), WidgetLength::Px(120))],
            ),
            edge(true, "", Vec::new()),
        ],
        corners: [BarEdge::Top, BarEdge::Right, BarEdge::Left, BarEdge::Bottom],
        next_toolbar: 3,
    }
}

/// `FOUR`에서 도구 모음 1(위 바 첫 위젯)의 고정 길이만 바꾼 값.
fn with_toolbar_length(px: i64) -> BarsView {
    let mut view = four();
    view.edges[1].widgets[0].length = WidgetLength::Px(px);
    view
}

/// 정본 `OFF_KEPT`: `FOUR`에서 오른쪽 사이드바를 껐다. 위젯은 남는다.
fn off_kept() -> BarsView {
    let mut view = four();
    view.edges[2].on = false;
    view
}

/// 정본 `WIDTHS`: 왼쪽 Narrow, 오른쪽 Wide(도구 모음 2).
fn widths() -> BarsView {
    let mut view = default_view();
    view.edges[0].width = "narrow".to_string();
    view.edges[2] = edge(
        true,
        "wide",
        vec![app(WidgetKind::Toolbar, Some(2), WidgetLength::Px(120))],
    );
    view.next_toolbar = 3;
    view
}

/// 정본 `NO_SIDEBAR`: 두 사이드바가 꺼지고 왼쪽은 비었다. 위 바가 나머지를 가진다.
fn no_sidebar() -> BarsView {
    BarsView {
        edges: [
            edge(false, "medium", Vec::new()),
            edge(
                true,
                "",
                vec![
                    app(WidgetKind::Logo, None, WidgetLength::Px(100)),
                    app(WidgetKind::Notifications, None, WidgetLength::Px(232)),
                    app(WidgetKind::Toolbar, Some(1), WidgetLength::Px(376)),
                ],
            ),
            edge(false, "narrow", Vec::new()),
            edge(false, "", Vec::new()),
        ],
        corners: default_view().corners,
        next_toolbar: 2,
    }
}

/// 정본 `NO_BAR`: 모든 바가 꺼지고 비었다.
fn no_bar() -> BarsView {
    let mut view = no_sidebar();
    view.edges[1] = edge(false, "", Vec::new());
    view
}

/// 정본 `Pane`: 창 콘텐츠 열처럼 panel 바탕, space-lg 안쪽, 콘텐츠 최대 폭. 메뉴를 열어 둔 프레임은 버튼 아래에 메뉴가
/// 설 자리를 둔다.
fn pane(
    ui: &mut egui::Ui,
    th: &Theme,
    label: &str,
    lang: &str,
    view: &BarsView,
    frame: BarsFrame<'_>,
) {
    let room = menu_room(th, &frame);
    ui.push_id(label, |ui| {
        ui.label(
            egui::RichText::new(label)
                .size(th.font_size_micro.value())
                .color(th.text_muted()),
        );
        let width = th
            .settings_content_max_width()
            .value()
            .min(ui.available_width());
        egui::Frame::new()
            .fill(th.bg_panel().to_egui())
            .stroke(egui::Stroke::new(
                th.border_width.value(),
                th.border_frame().to_egui(),
            ))
            .corner_radius(th.corner_radius.value())
            .inner_margin(th.spacing_lg.value())
            .show(ui, |ui| {
                ui.set_width(
                    (width - 2.0 * (th.spacing_lg.value() + th.border_width.value())).max(0.0),
                );
                let copy = |key: &str| t_lang_key(lang, key);
                let props = BarsPaneProps {
                    view,
                    copy: &copy,
                    lang,
                    plugin_widgets: &PLUGIN_WIDGETS,
                    frame,
                };
                let mut state = BarsPaneState::default();
                // 고정 프레임이라 조작은 버린다(정본 `inert`).
                drop(draw_bars_pane(ui, th, &props, &mut state));
                ui.add_space(room);
            });
    });
}

/// 열어 둔 메뉴의 높이: 항목 행과 패널 여백·테두리, 버튼과의 틈.
fn menu_room(th: &Theme, frame: &BarsFrame<'_>) -> f32 {
    let rows = if frame.add_open {
        // 로고·워크스페이스·알림·플러그인 표본·도구 모음.
        4 + PLUGIN_WIDGETS.len()
    } else if frame.move_open.is_some() {
        BarEdge::ORDER.len() - 1
    } else {
        return 0.0;
    };
    rows as f32 * th.menu_item_height().value()
        + th.spacing_xs.value() * 3.0
        + th.border_width.value() * 2.0
}

/// 정본 Stage `LiveSections`: 한 초안 위에서 실제로 편집되는 Bars와 Toolbars. 조작은 갤러리 안의 초안에만 쓴다.
fn live(ui: &mut egui::Ui, th: &Theme) {
    let id = ui.scope_id().with("settings-bars-live");
    let (mut bars, mut state, mut toolbars) = ui
        .data(|d| d.get_temp::<(BarsSettings, BarsPaneState, ToolbarsPaneState)>(id))
        .unwrap_or_default();
    let lang = crate::i18n::current_language();
    let copy = |key: &str| crate::i18n::t_lang_key(lang, key);
    live_frame(ui, th, "Appearance › Bars · live", |ui| {
        let view = BarsView::from_settings(&bars);
        let props = BarsPaneProps {
            view: &view,
            copy: &copy,
            lang,
            plugin_widgets: &[],
            frame: BarsFrame::default(),
        };
        let chosen = state.chosen();
        for action in draw_bars_pane(ui, th, &props, &mut state) {
            apply(&mut bars, chosen, action);
        }
    });
    live_frame(ui, th, "Appearance › Toolbars · live", |ui| {
        let view = ToolbarsView::from_settings(&bars);
        let props = ToolbarsPaneProps {
            view: &view,
            copy: &copy,
            lang,
            frame: ToolbarsFrame::default(),
        };
        for action in draw_toolbars_pane(ui, th, &props, &mut toolbars) {
            match action {
                ToolbarsAction::Swap { n, row, with } => bars.swap_toolbar_items(n, row, with),
                ToolbarsAction::Remove { n, row } => bars.remove_toolbar_item(n, row),
                ToolbarsAction::Add { n, id } => {
                    bars.add_toolbar_item(n, id);
                }
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(id, (bars, state, toolbars)));
}

/// Stage 한 칸: 라벨과 창 콘텐츠 열(panel 바탕, space-lg 안쪽, 콘텐츠 최대 폭).
fn live_frame(ui: &mut egui::Ui, th: &Theme, label: &str, body: impl FnOnce(&mut egui::Ui)) {
    ui.label(
        egui::RichText::new(label)
            .size(th.font_size_micro.value())
            .color(th.text_muted()),
    );
    let width = th
        .settings_content_max_width()
        .value()
        .min(ui.available_width());
    egui::Frame::new()
        .fill(th.bg_panel().to_egui())
        .stroke(egui::Stroke::new(
            th.border_width.value(),
            th.border_frame().to_egui(),
        ))
        .corner_radius(th.corner_radius.value())
        .inner_margin(th.spacing_lg.value())
        .show(ui, |ui| {
            ui.set_width(
                (width - 2.0 * (th.spacing_lg.value() + th.border_width.value())).max(0.0),
            );
            body(ui);
        });
}

/// 갤러리 초안에 조작 하나를 쓴다. 갤러리는 글꼴로 재지 않아 가로 시작 길이는 표 길이다(정본 키트와 같다).
fn apply(bars: &mut BarsSettings, edge: BarEdge, action: BarsAction) {
    let content = tasty_settings::no_content;
    match action {
        BarsAction::GiveCorner(corner, to) => bars.set_corner(corner, to),
        BarsAction::SetOn(on) => bars.set_bar_on(edge, on),
        BarsAction::SetWidth(step) => bars.set_sidebar_width(edge, step),
        BarsAction::ChooseLength { row, fill } => {
            let choice = if fill {
                LengthChoice::Fill
            } else {
                LengthChoice::Fixed
            };
            bars.choose_widget_length(edge, row, choice, &content);
        }
        BarsAction::SetLength { row, px } => {
            bars.set_widget_length(edge, row, WidgetLength::Px(px))
        }
        BarsAction::Swap { row, with } => bars.swap_widgets(edge, row, with),
        BarsAction::MoveTo { row, to } => {
            bars.move_widget_to(edge, row, to, &content);
        }
        BarsAction::Remove { row } => bars.remove_widget(edge, row),
        BarsAction::Add(Some(kind)) => {
            bars.add_widget(edge, kind, &content);
        }
        BarsAction::Add(None) => {}
    }
}

/// 정본 View `settings-bars-in-the-window`: 설정 창을 Appearance › Bars로 열어 위에서 자른 칸.
fn in_the_window(ui: &mut egui::Ui, th: &Theme) {
    let width = ui.available_width();
    super::super::settings_pages::settings_control_metrics::appearance_crop(
        ui,
        th,
        width,
        "settings.appearance.subtab.bars",
        |ui| {
            let view = default_view();
            let copy = |key: &str| crate::i18n::t_lang_key(crate::i18n::current_language(), key);
            let props = BarsPaneProps {
                view: &view,
                copy: &copy,
                lang: crate::i18n::current_language(),
                plugin_widgets: &[],
                frame: BarsFrame::default(),
            };
            let mut state = BarsPaneState::default();
            drop(draw_bars_pane(ui, th, &props, &mut state));
        },
    );
}

/// `settings-display-ui-scale-note`가 자르는 높이(정본 `crop="var(--tasty-size-300)"`, primitive size-300).
const DISPLAY_CROP_H: tasty_type_geometry::length::LogicalPx =
    tasty_type_geometry::length::LogicalPx(300.0);

/// 정본 View `settings-display-ui-scale-note`: 설정 창을 Appearance › Display로 열어 위에서 자른 칸. 섹션은 본체와 같은
/// 공용 그리기(`tasty_ui_widgets::display_section`)이고 Medium이 골라져 있다.
fn display_note(ui: &mut egui::Ui, th: &Theme) {
    let width = ui.available_width();
    let lang = crate::i18n::current_language();
    super::super::settings_pages::settings_control_metrics::appearance_crop_to(
        ui,
        th,
        width,
        DISPLAY_CROP_H,
        "settings.appearance.subtab.display",
        |ui| {
            let labels = ["small", "medium", "large"]
                .map(|key| t_lang_key(lang, &format!("settings.appearance.ui_scale_{key}")));
            let choices: Vec<tasty_ui_widgets::ScaleChoice<'_>> = ["small", "medium", "large"]
                .into_iter()
                .zip(&labels)
                .map(|(key, label)| tasty_ui_widgets::ScaleChoice {
                    key,
                    label,
                    factor: tasty_settings::AppearanceSettings::ui_scale_factor_for(key),
                })
                .collect();
            let heading = t_lang_key(lang, "settings.appearance.ui_scale_label");
            let note = t_lang_key(lang, "settings.appearance.ui_scale_note");
            let copy = tasty_ui_widgets::DisplayCopy {
                heading: &heading,
                note: &note,
                lang,
            };
            // 고정 표본이라 고른 카드는 버린다.
            tasty_ui_widgets::display_section(ui, th, &copy, &choices, "medium");
        },
    );
}

fn en(ui: &mut egui::Ui, th: &Theme, label: &str, view: &BarsView, frame: BarsFrame<'_>) {
    pane(ui, th, label, "en", view, frame);
}

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    let th = theme;
    spec::stage(ui, th, StageVariant::Column, |ui| live(ui, th));
    view(
        ui,
        th,
        "settings-bars-default · the default layout: the left sidebar alone, chosen · Logo, Workspaces (Fill), Notifications, Toolbar 1",
        |ui| {
            en(
                ui,
                th,
                "Appearance › Bars · default",
                &default_view(),
                BarsFrame::default(),
            )
        },
    );
    view(
        ui,
        th,
        "settings-bars-four-edges · all four bars on, mixed corners (top-left top, top-right right, bottom-left left, bottom-right bottom) · the top bar chosen · a plugin widget at a fixed length (sample data: k8s-lens)",
        |ui| {
            en(
                ui,
                th,
                "four bars · top bar chosen",
                &four(),
                BarsFrame {
                    edge: Some(BarEdge::Top),
                    ..Default::default()
                },
            )
        },
    );
    view(
        ui,
        th,
        "settings-bars-empty-bar · a bar on with no widgets: the bottom bar chosen",
        |ui| {
            en(
                ui,
                th,
                "bottom bar · on · no widgets",
                &four(),
                BarsFrame {
                    edge: Some(BarEdge::Bottom),
                    ..Default::default()
                },
            )
        },
    );
    view(
        ui,
        th,
        "settings-bars-bar-off · turning a bar off: the right sidebar off keeps Toolbar 2, drawn disabled · its edge is a dashed slot · an edge with no bar chosen (top, default layout)",
        |ui| {
            en(
                ui,
                th,
                "right sidebar · off · its widget kept, disabled",
                &off_kept(),
                BarsFrame {
                    edge: Some(BarEdge::Right),
                    ..Default::default()
                },
            );
            en(
                ui,
                th,
                "default layout · top bar chosen · no bar there",
                &default_view(),
                BarsFrame {
                    edge: Some(BarEdge::Top),
                    ..Default::default()
                },
            );
        },
    );
    view(
        ui,
        th,
        "settings-bars-no-sidebar · every layout is allowed, with no notice: both sidebars off and no Workspaces widget anywhere (the top bar chosen) · no bar at all (the left edge chosen)",
        |ui| {
            en(
                ui,
                th,
                "no sidebar · no Workspaces · top bar chosen",
                &no_sidebar(),
                BarsFrame {
                    edge: Some(BarEdge::Top),
                    ..Default::default()
                },
            );
            en(
                ui,
                th,
                "no bar at all · left edge chosen",
                &no_bar(),
                BarsFrame::default(),
            );
        },
    );
    view(
        ui,
        th,
        "settings-bars-length-range · the Fixed length is 1 to 8192 px and the field puts a number inside it, with no mark · 9000 typed: the draft takes 8192, and the field shows 8192 after Enter or leaving it · 0 typed: 1",
        |ui| {
            en(
                ui,
                th,
                "Toolbar 1 · 9000 typed, still in the field · no edge, no line · the draft holds 8192",
                &with_toolbar_length(8192),
                BarsFrame {
                    edge: Some(BarEdge::Top),
                    typed: Some((0, "9000")),
                    ..Default::default()
                },
            );
            en(
                ui,
                th,
                "Toolbar 1 · after Enter or leaving the field · 8192",
                &with_toolbar_length(8192),
                BarsFrame {
                    edge: Some(BarEdge::Top),
                    ..Default::default()
                },
            );
            en(
                ui,
                th,
                "Toolbar 1 · 0 typed, after Enter · 1",
                &with_toolbar_length(1),
                BarsFrame {
                    edge: Some(BarEdge::Top),
                    ..Default::default()
                },
            );
        },
    );
    view(
        ui,
        th,
        "settings-bars-widths · the width steps: left Narrow, right Wide · the Width select under the chosen sidebar",
        |ui| {
            en(
                ui,
                th,
                "left Narrow · right Wide · right sidebar chosen",
                &widths(),
                BarsFrame {
                    edge: Some(BarEdge::Right),
                    ..Default::default()
                },
            )
        },
    );
    view(
        ui,
        th,
        "settings-bars-add-widget · Add widget open on the top bar · Workspaces and the placed ones disabled · the Sidebars only tooltip open (sample data: k8s-lens)",
        |ui| {
            en(
                ui,
                th,
                "Add widget · top bar · tooltip on Workspaces",
                &four(),
                BarsFrame {
                    edge: Some(BarEdge::Top),
                    add_open: true,
                    tip: Some("workspaces"),
                    ..Default::default()
                },
            )
        },
    );
    view(
        ui,
        th,
        "settings-bars-add-widget-placed · Add widget open on the left sidebar · Logo placed · the Already placed tooltip open",
        |ui| {
            en(
                ui,
                th,
                "Add widget · left sidebar · tooltip on Logo",
                &default_view(),
                BarsFrame {
                    add_open: true,
                    tip: Some("logo"),
                    ..Default::default()
                },
            )
        },
    );
    view(
        ui,
        th,
        "settings-bars-move-to · Move to open on Workspaces (left sidebar, right sidebar off) · Top bar and Bottom bar disabled (Sidebars only), Right sidebar disabled (This bar is off) · two tooltips",
        |ui| {
            en(
                ui,
                th,
                "Move to · Workspaces · tooltip on Top bar",
                &off_kept(),
                BarsFrame {
                    move_open: Some(1),
                    tip: Some("top"),
                    ..Default::default()
                },
            );
            en(
                ui,
                th,
                "Move to · Workspaces · tooltip on Right sidebar",
                &off_kept(),
                BarsFrame {
                    move_open: Some(1),
                    tip: Some("right"),
                    ..Default::default()
                },
            );
        },
    );
    view(
        ui,
        th,
        "settings-bars-corner-tooltip · a corner button's tooltip: the corner and the bar that has it",
        |ui| {
            en(
                ui,
                th,
                "top-left corner · tooltip open",
                &four(),
                BarsFrame {
                    edge: Some(BarEdge::Top),
                    corner_tip: Some(BarCorner::TopLeft),
                    ..Default::default()
                },
            )
        },
    );
    view(
        ui,
        th,
        "settings-bars-keyboard · keyboard: an edge, the chosen edge (a bar and a slot), a corner button and a widget row's Move to with focus · an edge under the pointer",
        |ui| {
            en(
                ui,
                th,
                "focus on the top edge (a slot)",
                &default_view(),
                BarsFrame {
                    focus: Some(FrameFocus::Edge(BarEdge::Top)),
                    ..Default::default()
                },
            );
            en(
                ui,
                th,
                "focus on the chosen left edge: the ring inside the accent line",
                &default_view(),
                BarsFrame {
                    focus: Some(FrameFocus::Edge(BarEdge::Left)),
                    ..Default::default()
                },
            );
            en(
                ui,
                th,
                "focus on the chosen top edge, a slot: the ring inside the dashed border and the accent line",
                &default_view(),
                BarsFrame {
                    edge: Some(BarEdge::Top),
                    focus: Some(FrameFocus::Edge(BarEdge::Top)),
                    ..Default::default()
                },
            );
            en(
                ui,
                th,
                "focus on the top-left corner button",
                &four(),
                BarsFrame {
                    edge: Some(BarEdge::Top),
                    focus: Some(FrameFocus::Corner(BarCorner::TopLeft)),
                    ..Default::default()
                },
            );
            en(
                ui,
                th,
                "focus on Move to (row 2)",
                &default_view(),
                BarsFrame {
                    focus: Some(FrameFocus::MoveTo(1)),
                    ..Default::default()
                },
            );
            en(
                ui,
                th,
                "pointer over the left sidebar's edge",
                &four(),
                BarsFrame {
                    edge: Some(BarEdge::Top),
                    hover_edge: Some(BarEdge::Left),
                    ..Default::default()
                },
            );
        },
    );
    view(
        ui,
        th,
        "settings-bars-languages · ko, ja and zh-Hans · four bars, top bar chosen (sample data: k8s-lens)",
        |ui| {
            for lang in ["ko", "ja", "zh-Hans"] {
                pane(
                    ui,
                    th,
                    lang,
                    lang,
                    &four(),
                    BarsFrame {
                        edge: Some(BarEdge::Top),
                        ..Default::default()
                    },
                );
            }
        },
    );
    view(
        ui,
        th,
        "settings-bars-in-the-window · where it sits: Appearance › Bars after Display in the L2 list",
        |ui| in_the_window(ui, th),
    );
    view(
        ui,
        th,
        "settings-display-ui-scale-note · Appearance › Display: the UI scale note says what the scale zooms and that a sidebar keeps its width step",
        |ui| display_note(ui, th),
    );
    spec::meta(
        ui,
        th,
        &[
            ("place", "Appearance › Bars, after Display · L1 unchanged"),
            (
                "picture",
                "full content width × bars-picture-height 240 · bg-app · border-default 1px · radius · title bar strip bars-picture-titlebar-height · work area surface-terminal-focused-bg",
            ),
            (
                "bars in the picture",
                "bg-sidebar · separator toward the work area · sidebar thickness bars-picture-sidebar-narrow / -medium / -wide (88 / 108 / 132) · top and bottom bars-picture-band 28 · corner as the layout gives it",
            ),
            (
                "slot (no bar)",
                "bars-picture-off 20 · dashed border-control · plus icon-size-xs text-muted",
            ),
            (
                "chips",
                "widgets in order · bars-picture-chip-height 20 · surface-raised · border-default · radius-sm · micro text-secondary-raised · a Fill widget stretches down a sidebar",
            ),
            (
                "edge control",
                "one control per edge · hover overlay-hover · chosen: inset selection-edge-width accent-primary ring · focus: the control ring inside the edge's border and the chosen line, with a gap of focus-ring-offset",
            ),
            (
                "corner button",
                "IconButton sm, swap glyph, where two bars that are on meet · tooltip: the corner and the bar that has it · press gives the corner",
            ),
            (
                "widget row",
                "index · name (a plugin widget: an accent-agent dot) · Length select (Fixed; Fill too for Workspaces on a sidebar) · px field when Fixed, 1 to 8192 · up · down · Move to · remove",
            ),
            (
                "not allowed",
                "the menu item stays, disabled, with the reason as its tooltip (to its right): Sidebars only · Already placed · This bar is off",
            ),
            (
                "start length (px, UI scale 1)",
                "down: Logo 40 · Notifications 60 · Toolbar 120 · across: the larger of Logo 100, Notifications 232, Toolbar 376 and the content's length in the app (its font and language, rounded up to 4px) · Workspaces starts at Fill (Fixed starts it at 240)",
            ),
            (
                "moving a widget",
                "to a bar on the same axis it keeps its length (Fill only on a sidebar) · to the other axis it starts again at its kind's length there",
            ),
            (
                "menus",
                "below the button · surface-raised · border-default · shadow-popover · tools-menu-min / -max-width · first enabled item active · Up/Down over enabled items, Enter or Space picks · Escape closes it alone and returns focus · a press outside or Tab closes it",
            ),
            (
                "Tab order",
                "left, top, right, bottom edges · corner buttons · Use this bar · Width · each row's controls · Add widget",
            ),
            (
                "save",
                "draft: the picture and the lists follow each edit; the main window takes the layout on Save",
            ),
        ],
        &[
            TokenChip::without_color("bars-picture-height", "picture"),
            TokenChip::without_color("bars-picture-titlebar-height", "title bar strip"),
            TokenChip::without_color("bars-picture-band", "top and bottom bar"),
            TokenChip::without_color(
                "bars-picture-sidebar-medium",
                "sidebar (and -narrow, -wide)",
            ),
            TokenChip::without_color("bars-picture-off", "slot"),
            TokenChip::without_color("bars-picture-chip-height", "chip"),
            TokenChip::new(
                "accent-primary",
                "chosen edge",
                th.accent_primary().to_egui(),
            ),
            TokenChip::new(
                "text-secondary-raised",
                "chip label",
                th.text_secondary_raised().to_egui(),
            ),
            TokenChip::new(
                "state-disabled-fg",
                "rows of a bar that is off",
                th.state_disabled_fg().to_egui(),
            ),
        ],
    );
    spec::note(
        ui,
        th,
        "Why a picture and not a list of bars. Where a bar is, which corner it has and how long its widgets are read at a glance in the window's own shape. The picture is not to scale: the real lengths are the rows' values, and the window shows them after Save.",
    );
    spec::do_(
        ui,
        th,
        "Do keep a place a widget cannot go in the menu with its reason, so the user learns the rule where they tried.",
    );
    spec::dont(
        ui,
        th,
        "Don't drag widgets in the picture, hide a not-allowed place from a menu, or apply a change to the main window before Save.",
    );
}

#[cfg(test)]
#[path = "tests/settings_bars_tests.rs"]
mod tests;

/// 정본 View 한 칸. 공용 칸의 줄바꿈 줄은 라벨과 창 콘텐츠 열을 옆으로 놓으므로, 본문을 세로로 쌓아 라벨 아래에 열이
/// 서고 열이 칸 폭을 받게 한다.
fn view(ui: &mut egui::Ui, th: &Theme, name: &str, body: impl FnOnce(&mut egui::Ui)) {
    crate::catalog::layouts_bars_band::view(ui, th, name, |ui| {
        ui.vertical(body);
    });
}
