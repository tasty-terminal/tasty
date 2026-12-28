//! 펼친 사이드바의 입력을 만들고 화면 동작을 처리한다.

use crate::i18n::t;
use crate::intent::Intent;
use crate::runtime::engine::engine_read::EngineRead;
use crate::state::MainViewState;
use crate::theme;

use tasty_bay_layout::BaySide;
use tasty_sidebar::{
    CategorySectionView, DragSnapshot, SidebarFullAction, SidebarFullProps, WorkAreaSide,
    WorkspaceEntryView,
};

/// 워크스페이스 1개를 `WorkspaceEntryView` snapshot 으로 변환.
pub(super) fn entry_view(
    notices: &crate::adapters::ui::notices::attach_notice::AttachNotices,
    pending: Option<crate::state::PendingMove>,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    global_idx: usize,
    ws: &tasty_model::Workspace,
    active_ws: usize,
) -> WorkspaceEntryView {
    let surface_ids = ws.all_surface_ids();
    let view = WorkspaceEntryView {
        id: ws.id,
        closing: false,
        loading_since: None,
        name: ws.name.clone(),
        subtitle: ws.subtitle.clone(),
        description: ws.description.clone(),
        busy_count: engine.busy_count(&surface_ids),
        completion_count: engine
            .attention_count_of_kind(crate::core::AttentionKind::Completion, &surface_ids),
        needs_input_count: engine
            .attention_count_of_kind(crate::core::AttentionKind::NeedsInput, &surface_ids),
        attached: engine.live.occupancy.workspace_holder(ws.id).is_some(),
        is_mirror: ws.mirror,
        is_active: global_idx == active_ws,
        move_source: crate::adapters::ui::overlays::move_source::workspace_cue(
            engine, active_ws, pending,
        ) == Some(global_idx),
        attach_refusal: None,
        row_state: None,
    };
    super::remote_row::with_remote_row(view, notices, engine, ws)
}

/// 카테고리 표시가 켜져 있으면 저장된 순서로 그룹을 만든다. 행은 전역 워크스페이스 인덱스를 유지한다.
pub(super) fn build_category_sections(
    notices: &crate::adapters::ui::notices::attach_notice::AttachNotices,
    presentation: &dyn tasty_model::StructurePresentation,
    pending: Option<crate::state::PendingMove>,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    active_ws: usize,
) -> Option<Vec<CategorySectionView>> {
    if !engine.settings.general.workspace_categories_enabled {
        return None;
    }
    let workspaces_heading = t("sidebar.workspaces_heading").to_string();
    Some(
        engine
            .categories()
            .iter()
            .map(|cat| {
                let entries = engine
                    .workspaces_in_category(cat.id)
                    .into_iter()
                    .map(|(gi, ws)| (gi, entry_view(notices, pending, engine, gi, ws, active_ws)))
                    .collect();
                CategorySectionView {
                    id: cat.id,
                    label: if cat.is_normal() {
                        workspaces_heading.clone()
                    } else {
                        cat.name.clone()
                    },
                    collapsed: presentation.category_collapsed(cat.id),
                    entries,
                }
            })
            .collect(),
    )
}

/// 왼쪽 사이드바 루트 UI와 그 Bay UI의 id. 루트 UI의 id는 이 문자열로 만든다(`Id::unique`). egui 0.31에서
/// 왼쪽 사이드바를 그리던 `SidePanel::left("workspace_sidebar")`도 패널 id를 같은 문자열로 만들었다.
pub(crate) const SIDEBAR_ID: &str = "workspace_sidebar";

/// 오른쪽 사이드바 루트 UI와 그 Bay UI의 id. 왼쪽은 지금 값([`SIDEBAR_ID`])을 그대로 쓰고 오른쪽은 변을 넣은 새
/// 값이라(결정 C8), 두 사이드바의 스크롤 상태와 위젯 id가 섞이지 않는다.
pub(crate) const RIGHT_SIDEBAR_ID: &str = "workspace_sidebar_right";

/// `side` 사이드바의 루트 id.
pub(crate) fn sidebar_root_id(side: BaySide) -> &'static str {
    match side {
        BaySide::Right => RIGHT_SIDEBAR_ID,
        _ => SIDEBAR_ID,
    }
}

pub struct FullSidebarResult {
    pub collapse_clicked: bool,
    pub plugins_clicked: bool,
    pub accounts_clicked: bool,
    pub settings_clicked: bool,
    pub tools_rect: Option<(egui::Rect, usize)>,
}

/// 이번 프레임 배치의 `side` 변에 펼친 사이드바를 그린다. 폭은 배치에 적힌 값이다.
pub fn draw_full_sidebar(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    side: BaySide,
    scale_factor: f32,
    plugin_alert: usize,
) -> FullSidebarResult {
    let th = theme::theme();
    let active_ws = state.active_workspace_index(engine);
    let mut workspaces: Vec<WorkspaceEntryView> = engine
        .workspaces()
        .into_iter()
        .enumerate()
        .map(|(i, ws)| {
            entry_view(
                &state.attach_notices,
                state.move_slot.get(),
                engine,
                i,
                ws,
                active_ws,
            )
        })
        .collect();

    let mut sections = build_category_sections(
        &state.attach_notices,
        &state.navigation,
        state.move_slot.get(),
        engine,
        active_ws,
    );
    super::full::apply_attach_loading(state, engine, &mut workspaces, &mut sections);

    // 끌던 워크스페이스가 닫혔으면 드롭 없이 드래그를 끝낸다.
    if let Some(drag) = &state.dialogs.ws_drag
        && engine
            .find_workspace_index_for_id(drag.workspace_id)
            .is_none()
    {
        state.dialogs.ws_drag = None;
    }
    // 드래그는 시작한 변의 워크스페이스 위젯만 받는다(다른 변의 위젯은 그 좌표로 드롭을 내지 않는다).
    let drag = state
        .dialogs
        .ws_drag
        .as_ref()
        .filter(|d| d.side == side)
        .and_then(|d| {
            Some(DragSnapshot {
                ws_idx: engine.find_workspace_index_for_id(d.workspace_id)?,
                current_y: d.current_y,
            })
        });

    let tools_label = t("sidebar.tools_button");
    let collapse_label = t("sidebar.collapse_button").to_string();
    let plugins_label = t("button.plugins");
    let accounts_label = t("accounts_window.title");
    let settings_label = t("button.settings");
    let new_workspace_label = t("button.new_workspace");
    let workspaces_heading = t("sidebar.workspaces_heading");
    let occupied_hover = t("attach.occupied_workspace");
    let mirror_hover = t("attach.mirror_workspace");
    let mirror_pill_label = t("attach.mirror_pill_label");

    let mut result = FullSidebarResult {
        collapse_clicked: false,
        plugins_clicked: false,
        accounts_clicked: false,
        settings_clicked: false,
        tools_rect: None,
    };

    let mut deferred_actions: Vec<SidebarFullAction> = Vec::new();
    let mut resize_priority_hovered = false;
    let mut tooltips = Vec::new();
    let mut notifications_rect = None;
    let mut workspaces_slot = None;

    // 실제 modifier 입력을 switch_overlay로 판별해 숫자 키캡을 표시한다.
    let workspace_switch_held = {
        let mods = ctx.input(|i| i.modifiers);
        crate::adapters::ui::overlays::switch_overlay::workspace_switch_held(
            mods,
            crate::adapters::ui::input::shortcuts::super_held(ctx),
            &engine.settings.keybindings,
        )
    };
    let category_switch_held = engine.settings.general.workspace_categories_enabled && {
        let mods = ctx.input(|i| i.modifiers);
        crate::adapters::ui::overlays::switch_overlay::category_switch_held(
            mods,
            crate::adapters::ui::input::shortcuts::super_held(ctx),
            &engine.settings.keybindings,
        )
    };

    let notification_data = crate::adapters::ui::notices::notification::summary_data(engine);
    let notifications = notification_data.view(state.popups.is_open("notifications"));
    let Some(rect) = crate::adapters::ui::chrome::bay::bay_rect(
        ctx.viewport_rect(),
        &state.bay_layout,
        side,
        crate::adapters::ui::titlebar::top_inset(scale_factor),
        scale_factor,
    ) else {
        return result;
    };
    let work_area = WorkAreaSide::facing(side);
    let open_tools = super::tools::opened_from(state, side);
    let widgets =
        crate::adapters::ui::chrome::bars::SidebarWidgets::of(engine.settings, side, plugin_alert);
    let items = widgets.items();
    let specs = widgets.specs(
        &items,
        engine.settings.appearance.ui_scale_factor(),
        open_tools,
    );
    show_sidebar_bay(ctx, side, rect, th.bg_sidebar().to_egui(), |ui| {
        let props = SidebarFullProps {
            scope: crate::adapters::ui::chrome::bars::bar_scope(side),
            work_area,
            widgets: &[],
            notifications: &notifications,
            theme: &th,
            kb: &engine.settings.keybindings,
            workspaces: &workspaces,
            categories: sections.as_deref(),
            drag,
            tools_label,
            collapse_label: &collapse_label,
            plugins_label,
            accounts_label,
            settings_label,
            new_workspace_label,
            workspaces_heading,
            occupied_hover,
            mirror_hover,
            mirror_pill_label,
            plugin_alert,
            tools_open: false,
            workspace_switch_held,
            category_switch_held,
        };
        let result = props.draw_specs(ui, side, &specs);
        deferred_actions = result.actions;
        resize_priority_hovered = result.resize_priority_hovered;
        tooltips = result.tooltips;
        notifications_rect = result.notifications;
        workspaces_slot = result.workspaces;
    });
    state.resize_edge_widget_hovered |= resize_priority_hovered;
    state.sidebar_tooltips.extend(tooltips);
    // 알림은 한 번만 놓이므로 요약을 그린 사이드바는 많아야 하나다. 다른 사이드바가 그 자리를 지우지 않는다.
    if let Some(rect) = notifications_rect {
        state.notifications_summary = Some((rect, side));
    }

    // 구분선은 작업 영역과 만나는 변의 전체 길이다. 사각형은 작업 영역과 같은 배치 결과다.
    tasty_sidebar::paint_bay_separator(
        &ctx.layer_painter(separator_layer_id()),
        rect,
        work_area,
        separator_stroke(&th),
    );

    // 이 변에서 시작한 카드 드래그는 워크스페이스 위젯이 자리를 받지 못한 패스(고정 위젯이 자리를 다 차지해 0px)에
    // 드롭 없이 끝난다. 자리가 돌아와도 끝난 드래그는 되살아나지 않는다.
    if state
        .dialogs
        .ws_drag
        .as_ref()
        .is_some_and(|d| d.side == side)
        && workspaces_slot.is_none_or(|slot: egui::Rect| slot.height() <= 0.0)
    {
        state.dialogs.ws_drag = None;
    }

    let ws_count = engine.workspaces().len();

    for action in deferred_actions {
        match action {
            SidebarFullAction::About => crate::adapters::ui::notices::info_modal::show_about(state),
            SidebarFullAction::Collapse => result.collapse_clicked = true,
            SidebarFullAction::Plugins => result.plugins_clicked = true,
            SidebarFullAction::Accounts => result.accounts_clicked = true,
            SidebarFullAction::Settings => result.settings_clicked = true,
            SidebarFullAction::ToolsClicked(rect, widget) => {
                result.tools_rect = Some((rect, widget));
            }
            SidebarFullAction::NotificationsClicked(rect) => {
                crate::adapters::ui::notices::notification::toggle_from_summary(state, rect, side)
            }
            SidebarFullAction::WorkspaceClicked(i) => {
                state.switch_workspace(engine, i);
            }
            SidebarFullAction::WorkspaceContextMenu { ws_idx, x, y } => {
                if let Some(ws) = engine.workspace_at(ws_idx) {
                    state.dialogs.pending_native_menu =
                        Some(crate::state::PendingNativeMenu::Workspace {
                            workspace_id: ws.id,
                            x,
                            y,
                        });
                }
            }
            SidebarFullAction::DragStart { ws_idx, y } => {
                if let Some(ws) = engine.workspace_at(ws_idx) {
                    state.dialogs.ws_drag = Some(crate::state::WsDragState {
                        workspace_id: ws.id,
                        current_y: y,
                        side,
                    });
                }
            }
            SidebarFullAction::DragUpdate { y } => {
                if let Some(drag) = state.dialogs.ws_drag.as_mut() {
                    drag.current_y = y;
                }
            }
            SidebarFullAction::DragReleased {
                drop_target,
                target_category,
            } => {
                let dragged = state.dialogs.ws_drag.take();
                if let Some(from) =
                    dragged.and_then(|d| engine.find_workspace_index_for_id(d.workspace_id))
                {
                    let src_cat = engine
                        .workspace_at(from)
                        .expect("workspace index is valid")
                        .category;
                    match target_category {
                        Some(target_cat) if target_cat != src_cat => {
                            state.dispatch_intent(
                                crate::app::command::DomainIntent::SetWorkspaceCategory {
                                    workspace_id: engine
                                        .workspace_at(from)
                                        .expect("workspace index is valid")
                                        .id,
                                    category: target_cat,
                                }
                                .from_user_menu("sidebar_drag_category"),
                            );
                        }
                        _ => {
                            if let Some(to) = drop_target
                                && to < ws_count
                            {
                                state.move_workspace(engine, from, to);
                            }
                        }
                    }
                }
            }
            SidebarFullAction::NewWorkspace => {
                state.dispatch_intent(
                    Intent::NewWorkspace {
                        kind: None,
                        params: serde_json::Value::Null,
                        category: None,
                        cwd_source: state.focused_surface_id(engine),
                    }
                    .from_user_menu("sidebar_add_workspace"),
                );
            }
            SidebarFullAction::NewWorkspaceContextMenu { x, y } => {
                state.dialogs.pending_native_menu =
                    Some(crate::state::PendingNativeMenu::NewWorkspaceButton { x, y });
            }
            SidebarFullAction::CategoryHeaderToggle(cat_id) => {
                // 카테고리 접힘 상태는 레이아웃에 저장한다.
                state.dispatch_intent(
                    crate::intent::UiIntent::ToggleCategoryCollapsed { id: cat_id }
                        .from_user_menu("sidebar_category_header"),
                );
            }
            SidebarFullAction::CategoryHeaderContextMenu { cat_id, x, y } => {
                state.dialogs.pending_native_menu =
                    Some(crate::state::PendingNativeMenu::WorkspaceCategoryHeader { cat_id, x, y });
            }
            SidebarFullAction::BackgroundContextMenu { x, y } => {
                state.dialogs.pending_native_menu =
                    Some(crate::state::PendingNativeMenu::SidebarBackground { x, y });
            }
        }
    }

    result
}

/// `rect`(배치가 준 사이드바 사각형)에 사이드바 Bay UI를 열고 `add_contents`로 안쪽을 그린다.
///
/// egui `SidePanel`과 같이 배경 층에 그 변의 루트 UI([`sidebar_root_id`])를 만들고 그 아래에 같은 salt의 Bay UI를 연다. 그래서
/// 안쪽 스크롤 상태와 위젯 id가 패널로 그리던 때와 같은 값이다. 루트는 `Ui::new`라 크기 재는 패스와 추가 감지가 없다.
///
/// egui는 패널이 차지한 자리를 "포인터가 egui 위"로 본다(`is_pointer_over_area`, egui-winit의 누름 소비 판정).
/// `Ui::new`는 그 자리를 잡지 않으므로, 그리기 앞에 같은 변·같은 폭의 빈 패널([`reserve_bay_space`])로 자리만 잡는다.
pub(crate) fn show_sidebar_bay<R>(
    ctx: &egui::Context,
    side: BaySide,
    rect: egui::Rect,
    fill: egui::Color32,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    reserve_bay_space(ctx, side, rect);
    let root_id = egui::Id::unique(sidebar_root_id(side));
    let mut root = egui::Ui::new(
        ctx.clone(),
        root_id,
        egui::UiBuilder::new()
            .layer_id(egui::LayerId::background())
            .max_rect(rect),
    );
    root.set_clip_rect(rect);
    let kind = match side {
        BaySide::Right => egui::UiKind::RightPanel,
        _ => egui::UiKind::LeftPanel,
    };
    tasty_sidebar::show_bay(&mut root, root_id, Some(kind), rect, fill, add_contents)
}

/// 빈 패널로 egui가 남은 자리로 보는 사각형에서 Bay가 선 변의 띠를 뺀다. 그리지도 감지하지도 않는다(루트 hover 등록만
/// 있고, 바 내용보다 먼저 등록되어 그 아래에 있다). 띠는 앞서 선 패널(타이틀바 등)이 남긴 자리의 변에서 `rect`의 먼
/// 변까지다. 그래서 egui의 남은 자리는 배치(`solve`)의 작업 영역과 같다.
pub(crate) fn reserve_bay_space(ctx: &egui::Context, side: BaySide, rect: egui::Rect) {
    let room = ctx.root_ui(|ui| ui.available_rect_before_wrap());
    let id = egui::Id::unique(SIDEBAR_ID).with(("space", side));
    match side {
        BaySide::Left | BaySide::Right => {
            let panel = if side == BaySide::Right {
                egui::Panel::right(id)
            } else {
                egui::Panel::left(id)
            };
            ctx.root_ui(|root_ui| {
                panel
                    .exact_size(
                        if side == BaySide::Right {
                            room.right() - rect.left()
                        } else {
                            rect.right() - room.left()
                        }
                        .max(0.0),
                    )
                    .resizable(false)
                    .show_separator_line(false)
                    .frame(egui::Frame::NONE)
                    .show(root_ui, |_| {})
            });
        }
        BaySide::Top | BaySide::Bottom => {
            let panel = if side == BaySide::Bottom {
                egui::Panel::bottom(id)
            } else {
                egui::Panel::top(id)
            };
            ctx.root_ui(|root_ui| {
                panel
                    .exact_size(
                        if side == BaySide::Bottom {
                            room.bottom() - rect.top()
                        } else {
                            rect.bottom() - room.top()
                        }
                        .max(0.0),
                    )
                    .resizable(false)
                    .show_separator_line(false)
                    .frame(egui::Frame::NONE)
                    .show(root_ui, |_| {})
            });
        }
    }
}

/// 직전 패스에 사이드바 쪽이 WebView 위에 보이게 그린 사각형: 다시 여는 탭과 그 툴팁, 사이드바가 작업 영역 쪽으로
/// 띄운 툴팁. WebView는 이 자리를 그리지 않고 포인터 입력도 받지 않는다.
pub(crate) fn webview_holes(state: &MainViewState) -> impl Iterator<Item = egui::Rect> + '_ {
    state
        .sidebar_reopen_shown
        .into_iter()
        .flatten()
        .chain(state.bar_reopen_shown.into_iter().flatten())
        .chain(state.bar_reopen_tips.into_iter().flatten())
        .chain(state.sidebar_reopen_tip.into_iter().flatten())
        .chain(state.sidebar_tooltips.iter().copied())
}

/// WebView가 그리지 않고 입력도 받지 않을 안내 사각형(물리 px): 포커스를 받지 않는 팝업(복원 안내·단축키 도움말)과
/// [`webview_holes`]. WebView 동기화(`collect_html_surfaces`)가 이 목록으로 구멍을 낸다.
pub(crate) fn webview_notice_cards(
    state: &MainViewState,
    scale_factor: f32,
) -> Vec<tasty_model::PhysicalRect> {
    let physical = |r: egui::Rect| {
        tasty_model::LogicalRect {
            x: tasty_model::LogicalPx(r.min.x),
            y: tasty_model::LogicalPx(r.min.y),
            width: tasty_model::LogicalPx(r.width()),
            height: tasty_model::LogicalPx(r.height()),
        }
        .to_physical(scale_factor)
    };
    // 팝업 테두리는 픽셀 경계에 맞춘 값이다. f32 곱셈 오차만 남은 변을 정수로 붙여, 구멍을 바깥 정수로 넓힐 때
    // 그리지 않은 한 줄이 생기지 않게 한다.
    state
        .popups
        .quiet_popup_rects(&state.popup_paint, scale_factor)
        .into_iter()
        .map(|r| crate::state::pointer::webview_overlay::snap_float_noise(physical(r)))
        .chain(
            webview_holes(state)
                .chain(state.banners.card_rects())
                .map(physical),
        )
        .collect()
}

/// 사이드바 구분선이 그려지는 층.
pub(crate) fn separator_layer_id() -> egui::LayerId {
    egui::LayerId::new(egui::Order::Middle, egui::Id::unique("sidebar_separator"))
}

/// 사이드바 구분선의 붓. 정본처럼 양쪽 변 모두 `separator` 색이고 굵기는 `border_width`다.
pub(crate) fn separator_stroke(th: &tasty_type_appearance::theme::Theme) -> egui::Stroke {
    egui::Stroke::new(
        th.border_width.value(),
        th.separator.to_egui_premultiplied(),
    )
}

/// `side` 사이드바 구분선 중심의 x. 선이 사이드바 안쪽에 서도록 경계에서 선 굵기의 절반만큼 사이드바 쪽으로
/// 들인다. 그 사이드바가 보이지 않으면 `None`이다. 그리기와 같은 [`tasty_sidebar::separator_line`]으로 계산한다.
#[cfg(test)]
pub(crate) fn separator_x(
    screen: egui::Rect,
    layout: &tasty_bay_layout::BayLayout,
    side: BaySide,
    scale_factor: f32,
    th: &tasty_type_appearance::theme::Theme,
) -> Option<f32> {
    if !crate::adapters::ui::chrome::bay::sidebar_shown(layout, side) {
        return None;
    }
    let rect = crate::adapters::ui::chrome::bay::bay_rect(
        screen,
        layout,
        side,
        tasty_model::PhysicalPx(0.0),
        scale_factor,
    )?;
    let [top, _] =
        tasty_sidebar::separator_line(rect, WorkAreaSide::facing(side), th.border_width.value());
    Some(top.x)
}

pub(super) fn apply_attach_loading(
    state: &crate::state::MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    workspaces: &mut [WorkspaceEntryView],
    sections: &mut Option<Vec<CategorySectionView>>,
) {
    let since = |index| {
        engine.workspace_at(index).and_then(|workspace| {
            state
                .attach_pending
                .entries
                .iter()
                .filter(|entry| {
                    entry.workspace == workspace.id && !entry.receipt.finished() && entry.active()
                })
                .map(|entry| entry.receipt.admitted)
                .chain(
                    state
                        .attach_waits
                        .get(&workspace.id)
                        .into_iter()
                        .flatten()
                        .map(|wait| wait.admitted),
                )
                .min()
        })
    };
    // 저장된 원격 행은 연결을 시도하는 동안에도 같은 로딩 표시(LNB 스피너)를 쓴다.
    let since = |index| {
        since(index).or_else(|| {
            engine
                .workspace_at(index)
                .and_then(|ws| engine.remote_row_view(ws.id).trying_since)
        })
    };
    for (index, entry) in workspaces.iter_mut().enumerate() {
        entry.loading_since = since(index);
        if !state.closing.is_empty()
            && let Some(ws) = engine.workspace_at(index)
        {
            let ids = ws.all_surface_ids();
            entry.closing = !ids.is_empty() && ids.iter().all(|id| state.closing.contains(id));
        }
    }
    for section in sections.iter_mut().flatten() {
        section
            .entries
            .retain(|(index, _)| !workspaces.get(*index).is_some_and(|row| row.closing));
        for (index, entry) in &mut section.entries {
            entry.loading_since = since(*index);
        }
    }
}

#[cfg(test)]
#[path = "tests/full_tests.rs"]
mod tests;
