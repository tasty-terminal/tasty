//! 바 본체 래퍼. 설정과 창 상태에서 공용 뷰(`tasty_sidebar::draw_bar_view`, 사이드바는 `SidebarFullProps::draw_specs`)의
//! 입력을 만들고 상·하 바의 동작을 처리한다. 바의 사각형은 사이드바와 같은 배치(`bay::bay_rect`)에서 읽고, 배경 층에
//! 그린다.
//!
//! 위젯 목록·길이·도구 모음 항목은 설정의 해석 함수(`BarsSettings::resolve`) 하나에서 읽는다.

use tasty_bay_layout::{BaySide, StackLength};
use tasty_sidebar::{
    BarAction, BarProps, BarWidgetKind, BarWidgetSpec, BayWidget, ItemAction, SidebarAnchor,
    SidebarScope, SidebarWidgetSpec, ToolbarItemSpec, WorkAreaSide,
};

use crate::i18n::t;
use crate::runtime::engine_read::EngineRead;
use crate::settings::{BarEdge, BarWidget, Settings, WidgetKind, WidgetLength};
use crate::state::MainViewState;

/// 변마다의 바 이름. 위젯 자식 id·스크롤 상태·앵커 id를 바마다 나눈다.
pub(crate) fn bar_name(side: BaySide) -> &'static str {
    tasty_sidebar::sidebar_bar_name(side)
}

/// 오른쪽 사이드바의 범위. 왼쪽 사이드바는 지금 값([`SidebarScope::MAIN`])을 그대로 쓰고, 오른쪽은 변을 넣은 새
/// 값이다(결정 C8). 두 사이드바를 한 패스에 그려도 카드 hover·활성 행 추적·키캡 페이드·앵커가 섞이지 않는다.
pub(crate) const RIGHT_SIDEBAR_SCOPE: SidebarScope = SidebarScope("main_right");

/// 바 `side`를 그리는 범위. 오른쪽 사이드바만 [`RIGHT_SIDEBAR_SCOPE`]이고, 왼쪽 사이드바와 상·하 바는
/// [`SidebarScope::MAIN`]이다(상·하 바의 앵커는 바 이름으로 나뉜다).
pub(crate) fn bar_scope(side: BaySide) -> SidebarScope {
    match side {
        BaySide::Right => RIGHT_SIDEBAR_SCOPE,
        _ => SidebarScope::MAIN,
    }
}

/// Bay 변을 설정의 변으로.
pub(crate) fn edge_of(side: BaySide) -> BarEdge {
    match side {
        BaySide::Left => BarEdge::Left,
        BaySide::Right => BarEdge::Right,
        BaySide::Top => BarEdge::Top,
        BaySide::Bottom => BarEdge::Bottom,
    }
}

/// 변 하나의 유효 위젯 목록(설정 길이, UI 배율 1).
pub(crate) fn bar_widgets(settings: &Settings, side: BaySide) -> Vec<BarWidget> {
    settings.bars.resolve().edge(edge_of(side)).to_vec()
}

/// 시험용: 기본 사이드바 위젯을 `side`(`"left"`·`"right"`) 사이드바에만 둔 바 설정. 다른 사이드바는 꺼지고 빈
/// 목록이다(꺼진 바의 위젯도 한 번만 놓는 규칙에 들므로 옮길 때 비운다).
#[cfg(test)]
pub(crate) fn sidebar_on(side: &str) -> crate::settings::BarsSettings {
    let mut bars = crate::settings::BarsSettings::default();
    if side == "right" {
        bars.right.widgets = std::mem::take(&mut bars.left.widgets);
        bars.left.on = false;
        bars.right.on = true;
    }
    bars
}

/// 시험용: 상·하 바에 놓은 위젯을 사용자가 편집 화면에서 옮겨 놓은 꼴로 맞춘다. 번호 없는 도구 모음은 새 번호와
/// Tools·Plugins·Settings·Collapse 항목을 받고, 상·하 바에 놓은 로고·알림은 사이드바 목록에서 빠진다.
#[cfg(test)]
pub(crate) fn place_band_widgets(bars: &mut crate::settings::BarsSettings) {
    let mut placed = Vec::new();
    for band in [&mut bars.top, &mut bars.bottom] {
        for w in &mut band.widgets {
            if w.kind == "toolbar" && w.n.is_none() {
                w.n = Some(bars.next_toolbar);
                bars.toolbars.insert(
                    bars.next_toolbar.to_string(),
                    ["tools", "plugins", "settings", "collapse"]
                        .map(str::to_string)
                        .to_vec(),
                );
                bars.next_toolbar += 1;
            } else if w.kind != "toolbar" {
                placed.push(w.kind.clone());
            }
        }
    }
    for side in [&mut bars.left, &mut bars.right] {
        side.widgets.retain(|w| !placed.contains(&w.kind));
    }
}

/// 위젯 인스턴스 하나의 비교 키: 종류, 해석한 설정 길이, 도구 모음 번호와 그 항목 id 목록.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WidgetKey {
    pub(crate) kind: WidgetKind,
    pub(crate) length: WidgetLength,
    pub(crate) n: Option<i32>,
    pub(crate) items: Vec<String>,
}

/// 바의 유효 위젯 목록을 인스턴스 키로. 바에서 연 메뉴는 이 값이 열 때와 달라지면 닫는다. 같은 바의 도구 모음 둘을
/// 바꾸거나, 연 Tools 항목을 옮기거나 지우거나, 다른 항목만 바꿔도 다른 목록이다.
pub(crate) fn widget_list(settings: &Settings, side: BaySide) -> Vec<WidgetKey> {
    let resolved = settings.bars.resolve();
    resolved
        .edge(edge_of(side))
        .iter()
        .map(|w| WidgetKey {
            kind: w.kind,
            length: w.length,
            n: w.n,
            items: w.n.map(|n| resolved.items(n).to_vec()).unwrap_or_default(),
        })
        .collect()
}

/// 도구 모음의 항목 id를 그리기 항목으로. 앱 항목은 Tools(드롭다운)·Plugins(배지)·Settings·Collapse(아이콘만, 놓인
/// 변의 접기 글리프)다. 앱이 모르는 id는 저장 목록에만 남고 아직 그리지 않는다.
pub(crate) fn toolbar_items(
    ids: &[String],
    work_area: WorkAreaSide,
    plugin_alert: usize,
) -> Vec<ToolbarItemSpec<'static>> {
    ids.iter()
        .filter_map(|id| {
            let (action, icon, label, dropdown, count, icon_only) = match id.as_str() {
                "tools" => (
                    ItemAction::Tools,
                    tasty_icons::TOOLS,
                    t("sidebar.tools_button"),
                    true,
                    0,
                    false,
                ),
                "plugins" => (
                    ItemAction::Plugins,
                    tasty_icons::PLUG,
                    t("button.plugins"),
                    false,
                    plugin_alert,
                    false,
                ),
                "settings" => (
                    ItemAction::Settings,
                    tasty_icons::SETTINGS,
                    t("button.settings"),
                    false,
                    0,
                    false,
                ),
                "collapse" => (
                    ItemAction::Collapse,
                    work_area.collapse_glyph(),
                    t("sidebar.collapse_button"),
                    false,
                    0,
                    true,
                ),
                _ => return None,
            };
            Some(ToolbarItemSpec {
                action,
                icon,
                label,
                dropdown,
                count,
                icon_only,
                look: None,
            })
        })
        .collect()
}

/// 사이드바 위젯 종류를 공용 뷰의 종류로. 로고는 사이드바의 머리 행이다.
fn bay_widget(kind: WidgetKind) -> BayWidget {
    match kind {
        WidgetKind::Logo => BayWidget::Header,
        WidgetKind::Workspaces => BayWidget::Workspaces,
        WidgetKind::Notifications => BayWidget::Notifications,
        WidgetKind::Toolbar => BayWidget::Toolbar,
    }
}

/// 사이드바 `side`에 그릴 위젯: 해석한 위젯과 그 도구 모음의 그리기 항목. [`sidebar_specs`]가 이 값을 빌려 쓴다.
pub(crate) struct SidebarWidgets {
    widgets: Vec<BarWidget>,
    items: Vec<Vec<ToolbarItemSpec<'static>>>,
}

impl SidebarWidgets {
    /// 설정에서 사이드바 `side`의 위젯과 항목을 만든다.
    pub(crate) fn of(settings: &Settings, side: BaySide, plugin_alert: usize) -> Self {
        let resolved = settings.bars.resolve();
        let widgets = resolved.edge(edge_of(side)).to_vec();
        let work_area = WorkAreaSide::facing(side);
        let items = widgets
            .iter()
            .map(|w| match w.n {
                Some(n) => toolbar_items(resolved.items(n), work_area, plugin_alert),
                None => Vec::new(),
            })
            .collect();
        Self { widgets, items }
    }

    /// 공용 뷰 입력. 길이는 설정 값 × UI 배율, 워크스페이스의 채우기는 남은 길이다. `open_tools`는 열린 Tools 메뉴를
    /// 연 위젯의 목록 위치다.
    pub(crate) fn specs(&self, zoom: f32, open_tools: Option<usize>) -> Vec<SidebarWidgetSpec<'_>> {
        self.widgets
            .iter()
            .zip(&self.items)
            .enumerate()
            .map(|(index, (w, items))| SidebarWidgetSpec {
                kind: bay_widget(w.kind),
                length: Some(match w.length {
                    WidgetLength::Px(px) => {
                        StackLength::Fixed(tasty_type_geometry::length::LogicalPx(px as f32 * zoom))
                    }
                    WidgetLength::Fill => StackLength::Fill(1.0),
                }),
                items: (w.kind == WidgetKind::Toolbar).then_some(items.as_slice()),
                n: w.n,
                tools_open: open_tools == Some(index),
            })
            .collect()
    }

    /// 이 사이드바의 접기 버튼 원천: 머리 행의 접기 버튼(로고가 있고 Collapse 항목이 없음) 또는 목록 순서로 첫
    /// Collapse 항목(도구 모음 번호와 항목 위치). 둘 다 없으면 `None`이다.
    pub(crate) fn collapse_source(&self) -> Option<CollapseSource> {
        let item = self.widgets.iter().zip(&self.items).find_map(|(w, items)| {
            let index = items
                .iter()
                .position(|item| item.action == ItemAction::Collapse)?;
            Some(CollapseSource::Item { n: w.n?, index })
        });
        item.or_else(|| {
            self.widgets
                .iter()
                .any(|w| w.kind == WidgetKind::Logo)
                .then_some(CollapseSource::Header)
        })
    }
}

/// 사이드바 접기 버튼의 원천. 다시 여는 탭은 이 버튼의 마지막 높이에 서고, 원천이 바뀌면 그 기록을 버린다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CollapseSource {
    /// 로고 머리 행의 접기 버튼.
    Header,
    /// 도구 모음 `n`의 `index`번째 항목(Collapse).
    Item { n: i32, index: usize },
}

/// 튜토리얼이 가리킬 앵커 자리. 이번 패스에 그린 후보 중 변 순서(왼쪽 사이드바 → 오른쪽 사이드바 → 위 → 아래)로,
/// 같은 바 안에서는 목록 순서로 첫 보이는 후보다(결정 C5).
pub(crate) fn tutorial_anchor(
    ctx: &egui::Context,
    settings: &Settings,
    anchor: SidebarAnchor,
) -> Option<egui::Rect> {
    crate::adapters::ui::bay::SIDEBAR_SIDES
        .into_iter()
        .find_map(|side| anchor.rect_in(ctx, bar_scope(side)))
        .or_else(|| {
            [BaySide::Top, BaySide::Bottom]
                .into_iter()
                .find_map(|side| {
                    (0..bar_widgets(settings, side).len()).find_map(|widget| {
                        anchor.bar_rect(ctx, bar_scope(side), bar_name(side), widget)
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

/// 가로 바에 서는 위젯 종류를 공용 뷰의 종류로. 워크스페이스는 해석이 가로 바에서 버리므로 오지 않는다.
fn kind_of(kind: WidgetKind) -> Option<BarWidgetKind> {
    match kind {
        WidgetKind::Logo => Some(BarWidgetKind::Logo),
        WidgetKind::Notifications => Some(BarWidgetKind::Notifications),
        WidgetKind::Toolbar => Some(BarWidgetKind::Toolbar),
        WidgetKind::Workspaces => None,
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
    let resolved = engine.settings.bars.resolve();
    let list = resolved.edge(edge_of(side));
    let items: Vec<Vec<ToolbarItemSpec<'static>>> = list
        .iter()
        .map(|w| match w.n {
            Some(n) => toolbar_items(resolved.items(n), work_area, plugin_alert),
            None => Vec::new(),
        })
        .collect();
    let widgets: Vec<BarWidgetSpec<'_>> = list
        .iter()
        .zip(&items)
        .filter_map(|(w, items)| {
            let length = match w.length {
                WidgetLength::Px(px) => px as f32 * zoom,
                WidgetLength::Fill => return None,
            };
            Some(BarWidgetSpec {
                kind: kind_of(w.kind)?,
                length,
                items,
            })
        })
        .collect();
    let notification_data = super::notification::summary_data(engine);
    let notifications = notification_data.view(state.popups.is_open("notifications"));
    let open_tools = super::sidebar::tools::opened_from(state, side);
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
                widget,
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
