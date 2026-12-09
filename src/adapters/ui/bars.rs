//! 상단바·하단바 본체 래퍼. 설정과 창 상태에서 공용 뷰(`tasty_sidebar::draw_bar_view`)의 입력을 만들고 동작을
//! 처리한다. 바의 사각형은 사이드바와 같은 배치(`bay::bay_rect`)에서 읽고, 배경 층에 그린다.
//!
//! 한 번만 놓는 위젯(로고·알림)의 자리 규칙(R3)도 여기서 정한다: 상·하 바에 놓인 것은 사이드바 목록에서 빠진다.

use tasty_bay_layout::BaySide;
use tasty_sidebar::{
    BarAction, BarProps, BarWidgetKind, BarWidgetSpec, BayWidget, ItemAction, SidebarAnchor,
    SidebarScope, ToolbarItemSpec, WorkAreaSide,
};

use crate::i18n::t;
use crate::runtime::engine_read::EngineRead;
use crate::settings::{BandWidget, BandWidgetKind, Settings};
use crate::state::MainViewState;

/// 변마다의 바 이름. 위젯 자식 id·스크롤 상태·앵커 id를 바마다 나눈다.
pub(crate) fn bar_name(side: BaySide) -> &'static str {
    match side {
        BaySide::Left => "left",
        BaySide::Right => "right",
        BaySide::Top => "top",
        BaySide::Bottom => "bottom",
    }
}

/// 사이드바의 유효 위젯 목록. 기본 목록에서 상·하 바(꺼진 바 포함)에 놓인 로고(머리 행)와 알림을 뺀다.
pub(crate) fn sidebar_widgets(settings: &Settings) -> Vec<BayWidget> {
    let bars = &settings.bars;
    tasty_sidebar::DEFAULT_STACK
        .into_iter()
        .filter(|widget| match widget {
            BayWidget::Header => !bars.placed_on_a_band(BandWidgetKind::Logo),
            BayWidget::Notifications => !bars.placed_on_a_band(BandWidgetKind::Notifications),
            BayWidget::Workspaces | BayWidget::Toolbar => true,
        })
        .collect()
}

/// 상단바 또는 하단바의 유효 위젯 목록(설정 길이, UI 배율 1).
pub(crate) fn band_widgets(settings: &Settings, side: BaySide) -> Vec<BandWidget> {
    let (top, bottom) = settings.bars.band_widgets();
    match side {
        BaySide::Bottom => bottom,
        _ => top,
    }
}

/// 위젯 인스턴스 하나의 비교 키: 종류 이름과 길이(상·하 바, 해석한 설정 정수 길이). 사이드바 위젯은 길이가 없다.
pub(crate) type WidgetKey = (&'static str, Option<i64>);

/// 바의 유효 위젯 목록을 인스턴스 키로. 바에서 연 메뉴는 이 값이 열 때와 달라지면 닫는다. 같은 종류 둘의 순서가
/// 바뀌어도 길이가 다르면 다른 목록이다.
pub(crate) fn widget_list(settings: &Settings, side: BaySide) -> Vec<WidgetKey> {
    match side {
        BaySide::Top | BaySide::Bottom => {
            let (top, bottom) = settings.bars.band_lists();
            let list = if side == BaySide::Bottom { bottom } else { top };
            list.into_iter()
                .map(|(kind, length)| (kind.name(), Some(length)))
                .collect()
        }
        BaySide::Left | BaySide::Right => sidebar_widgets(settings)
            .iter()
            .map(|w| {
                let name = match w {
                    BayWidget::Header => "header",
                    BayWidget::Workspaces => "workspaces",
                    BayWidget::Notifications => "notifications",
                    BayWidget::Toolbar => "toolbar",
                };
                (name, None)
            })
            .collect(),
    }
}

/// 튜토리얼이 가리킬 앵커 자리. 이번 패스에 그린 후보 중 변 순서(사이드바 → 위 → 아래)로, 같은 바 안에서는 목록
/// 순서로 첫 보이는 후보다(결정 C5).
pub(crate) fn tutorial_anchor(
    ctx: &egui::Context,
    settings: &Settings,
    anchor: SidebarAnchor,
) -> Option<egui::Rect> {
    anchor.rect(ctx).or_else(|| {
        [BaySide::Top, BaySide::Bottom]
            .into_iter()
            .find_map(|side| {
                (0..band_widgets(settings, side).len()).find_map(|widget| {
                    anchor.bar_rect(ctx, SidebarScope::MAIN, bar_name(side), widget)
                })
            })
    })
}

/// 보이는 상단바·하단바를 각각 그린다.
pub(crate) fn draw_bars(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    scale_factor: f32,
    plugin_alert: usize,
) {
    for side in [BaySide::Top, BaySide::Bottom] {
        draw_band(ctx, state, engine, side, scale_factor, plugin_alert);
    }
}

fn kind_of(kind: BandWidgetKind) -> BarWidgetKind {
    match kind {
        BandWidgetKind::Logo => BarWidgetKind::Logo,
        BandWidgetKind::Notifications => BarWidgetKind::Notifications,
        BandWidgetKind::Toolbar => BarWidgetKind::Toolbar,
    }
}

/// 바 하나를 그리고 동작을 처리한다. 접혔거나 꺼진 바는 그리지 않는다.
fn draw_band(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    side: BaySide,
    scale_factor: f32,
    plugin_alert: usize,
) {
    if !state.bay_layout.is_shown(side) {
        return;
    }
    let Some(rect) = super::bay::bay_rect(
        ctx.screen_rect(),
        &state.bay_layout,
        side,
        super::titlebar::top_inset(scale_factor),
        scale_factor,
    ) else {
        return;
    };
    let th = crate::theme::theme();
    let zoom = engine.settings.appearance.ui_scale_factor();
    let work_area = WorkAreaSide::facing(side);
    let items = [
        ToolbarItemSpec {
            action: ItemAction::Tools,
            icon: tasty_icons::TOOLS,
            label: t("sidebar.tools_button"),
            dropdown: true,
            count: 0,
            icon_only: false,
            look: None,
        },
        ToolbarItemSpec {
            action: ItemAction::Plugins,
            icon: tasty_icons::PLUG,
            label: t("button.plugins"),
            dropdown: false,
            count: plugin_alert,
            icon_only: false,
            look: None,
        },
        ToolbarItemSpec {
            action: ItemAction::Settings,
            icon: tasty_icons::SETTINGS,
            label: t("button.settings"),
            dropdown: false,
            count: 0,
            icon_only: false,
            look: None,
        },
        ToolbarItemSpec {
            action: ItemAction::Collapse,
            icon: work_area.collapse_glyph(),
            label: t("sidebar.collapse_button"),
            dropdown: false,
            count: 0,
            icon_only: true,
            look: None,
        },
    ];
    let list = band_widgets(engine.settings, side);
    let widgets: Vec<BarWidgetSpec<'_>> = list
        .iter()
        .map(|w| BarWidgetSpec {
            kind: kind_of(w.kind),
            length: w.length.value() * zoom,
            items: if w.kind == BandWidgetKind::Toolbar {
                &items
            } else {
                &[]
            },
        })
        .collect();
    let notification_data = super::notification::summary_data(engine);
    let notifications = notification_data.view(state.popups.is_open("notifications"));
    let open_tools = super::sidebar::tools::opened_from_bar(state, side);
    let bar = bar_name(side);
    let result = show_band_bay(ctx, side, rect, th.bg_sidebar().to_egui(), |ui| {
        tasty_sidebar::draw_bar_view(
            ui,
            &BarProps {
                theme: &th,
                scope: SidebarScope::MAIN,
                bar,
                work_area,
                widgets: &widgets,
                notifications: &notifications,
                open_tools,
            },
        )
    });
    state.resize_edge_widget_hovered |= result.resize_priority_hovered;
    state.sidebar_tooltips.extend(result.tooltips);
    if let Some(summary) = result.notifications {
        state.notifications_summary = Some((summary, side));
    }
    tasty_sidebar::paint_bay_separator(
        &ctx.layer_painter(super::sidebar::full::separator_layer_id()),
        rect,
        work_area,
        super::sidebar::full::separator_stroke(&th),
    );
    drop(th);

    for action in result.actions {
        match action {
            BarAction::Collapse => {
                // 배치는 다음 프레임 앞에서 다시 계산한다.
                match side {
                    BaySide::Bottom => state.bottom_bar_visible = false,
                    _ => state.top_bar_visible = false,
                }
                ctx.request_repaint();
            }
            BarAction::Plugins => state.plugins_open = true,
            BarAction::Settings => state.settings_open_requested = true,
            BarAction::Tools { widget, rect } => super::sidebar::tools::open_tools_menu(
                ctx,
                state,
                rect,
                side,
                Some(widget),
                widget_list(engine.settings, side),
            ),
            BarAction::Notifications(rect) => {
                super::notification::toggle_from_summary(state, rect, side);
            }
        }
    }
}

/// `rect`(배치가 준 상·하 바 사각형)에 바 UI를 열고 `add_contents`로 안쪽을 그린다. 사이드바와 같이 배경 층
/// `Ui::new` 루트(바마다 id) 아래에 Bay UI를 열고, 그 앞에 egui가 바 자리를 "egui 위"로 보게 빈 패널로 자리를 잡는다.
fn show_band_bay<R>(
    ctx: &egui::Context,
    side: BaySide,
    rect: egui::Rect,
    fill: egui::Color32,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    super::sidebar::full::reserve_bay_space(ctx, side, rect);
    let id = egui::Id::new(("tasty_bar", bar_name(side)));
    let mut root = egui::Ui::new(
        ctx.clone(),
        id,
        egui::UiBuilder::new()
            .layer_id(egui::LayerId::background())
            .max_rect(rect),
    );
    root.set_clip_rect(rect);
    tasty_sidebar::show_bay(&mut root, id, None, rect, fill, add_contents)
}

#[cfg(test)]
#[path = "bars_tests.rs"]
mod tests;
