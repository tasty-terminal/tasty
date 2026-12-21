//! 설정된 키바인딩을 그룹 순서대로 비교해 처음 매칭된 액션을 실행한다.
//! 그룹 순서도 충돌 우선순위에 영향을 준다.

use crate::runtime::engine::engine_read::EngineRead;

use crate::intent::{Intent, UiIntent};
use crate::model::SplitDirection;
use crate::view::main::MainView;

use super::captured::NodeCommands;
use super::{send_app_event, target_explorer_surface_id};
use crate::state::focusing::command_target::CommandTarget;

/// 같은 창·프레임에서 얻은 셀 크기와 배율을 함께 전달한다.
#[derive(Clone, Copy)]
pub(crate) struct CellGeometry {
    pub w: crate::model::PhysicalPx,
    pub h: crate::model::PhysicalPx,
    /// 논리↔물리 변환 배율. pane 보더가 논리라 레이아웃 계산에 필요하다.
    pub scale_factor: f32,
}

/// 키바인딩 프리셋과 구별되는 workspace/tab/pane 레이아웃 적용 범위.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PresetApplyScope {
    Workspace,
    Tab,
    Pane,
}

impl MainView {
    #[allow(clippy::too_many_arguments)] // reason: keybinding dispatch context
    pub(crate) fn handle_keybinding_shortcuts(
        state: &mut crate::state::MainViewState,
        engine: &EngineRead<'_>,
        commands: NodeCommands<'_>,
        target: &CommandTarget,
        terminal_rect: crate::model::PhysicalRect,
        cells: CellGeometry,
        proxy: &winit::event_loop::EventLoopProxy<crate::AppEvent>,
    ) -> bool {
        let t = target;
        if Self::match_create_bindings(state, engine, t, commands) {
            return true;
        }
        if Self::match_split_bindings(state, engine, t, commands, terminal_rect, cells) {
            return true;
        }
        if Self::match_panel_bindings(state, engine, t, commands, proxy) {
            return true;
        }
        if Self::match_close_bindings(state, engine, t, commands, terminal_rect, cells) {
            return true;
        }
        if Self::match_focus_bindings(state, engine, t, commands) {
            return true;
        }
        if Self::match_sidebar_bindings(state, engine, commands) {
            return true;
        }
        if Self::match_restore_quit_bindings(
            state,
            engine,
            t,
            commands,
            terminal_rect,
            cells,
            proxy,
        ) {
            return true;
        }
        if Self::match_convert_bindings(state, engine, t, commands) {
            return true;
        }
        if Self::match_capture_bindings(state, engine, t, commands, proxy) {
            return true;
        }
        if Self::match_window_tab_bindings(state, engine, t, commands, terminal_rect, cells, proxy)
        {
            return true;
        }
        if Self::match_rename_bindings(state, engine, t, commands) {
            return true;
        }
        for action in ["viewer_prev", "viewer_next"] {
            if commands.has(action)
                && (super::surface_actions::held_for_draft(state, engine, t, action)
                    || super::file_step(state, engine, t, action))
            {
                return true;
            }
        }
        if commands.has("refresh")
            && (super::surface_actions::held_for_draft(state, engine, t, "refresh")
                || super::request_target_surface_refresh(
                    state,
                    engine,
                    t,
                    crate::intent::RefreshTrigger::Shortcut,
                ))
        {
            return true;
        }
        if Self::match_explorer_bindings(state, engine, t, commands) {
            return true;
        }
        if Self::match_preset_bindings(state, engine, t, commands) {
            return true;
        }
        if Self::match_tools_menu_bindings(state, engine, t, commands) {
            return true;
        }
        if Self::match_copy_rename_bindings(state, engine, t, commands) {
            return true;
        }
        false
    }

    pub(super) fn match_create_bindings(
        state: &mut crate::state::MainViewState,
        engine: &EngineRead<'_>,
        t: &CommandTarget,
        commands: NodeCommands<'_>,
    ) -> bool {
        if commands.has("new_workspace") {
            let category = t.find_workspace(engine).map(|ws| ws.category);
            state.dispatch_intent(
                Intent::NewWorkspace {
                    kind: None,
                    params: serde_json::Value::Null,
                    category,
                    cwd_source: t.cwd_source(),
                }
                .from_user_shortcut("new_workspace"),
            );
            return true;
        }
        if commands.has("new_tab") {
            super::structure::new_terminal_tab(state, engine, t, "new_tab");
            return true;
        }
        false
    }

    #[allow(clippy::too_many_arguments)] // reason: keybinding dispatch context
    fn match_split_bindings(
        state: &mut crate::state::MainViewState,
        engine: &EngineRead<'_>,
        t: &CommandTarget,
        commands: NodeCommands<'_>,
        terminal_rect: crate::model::PhysicalRect,
        cells: CellGeometry,
    ) -> bool {
        if commands.has("split_pane_vertical") {
            super::structure::split_pane(
                state,
                engine,
                t,
                SplitDirection::Vertical,
                "split_pane_vertical",
            );
            state.resize_all(
                engine,
                terminal_rect,
                cells.w.value(),
                cells.h.value(),
                cells.scale_factor,
            );
            return true;
        }
        if commands.has("split_pane_horizontal") {
            super::structure::split_pane(
                state,
                engine,
                t,
                SplitDirection::Horizontal,
                "split_pane_horizontal",
            );
            state.resize_all(
                engine,
                terminal_rect,
                cells.w.value(),
                cells.h.value(),
                cells.scale_factor,
            );
            return true;
        }
        if commands.has("split_surface_vertical") {
            super::structure::split_surface(
                state,
                engine,
                t,
                SplitDirection::Vertical,
                "split_surface_vertical",
            );
            state.resize_all(
                engine,
                terminal_rect,
                cells.w.value(),
                cells.h.value(),
                cells.scale_factor,
            );
            return true;
        }
        if commands.has("split_surface_horizontal") {
            super::structure::split_surface(
                state,
                engine,
                t,
                SplitDirection::Horizontal,
                "split_surface_horizontal",
            );
            state.resize_all(
                engine,
                terminal_rect,
                cells.w.value(),
                cells.h.value(),
                cells.scale_factor,
            );
            return true;
        }
        false
    }

    fn match_panel_bindings(
        state: &mut crate::state::MainViewState,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        t: &CommandTarget,
        commands: NodeCommands<'_>,
        proxy: &winit::event_loop::EventLoopProxy<crate::AppEvent>,
    ) -> bool {
        if commands.has("toggle_settings") {
            send_app_event(proxy, crate::AppEvent::OpenSettings);
            return true;
        }
        if commands.has("toggle_notifications") {
            crate::adapters::ui::notices::notification::toggle_from_shortcut(
                state,
                "toggle_notifications",
            );
            return true;
        }
        if commands.has("toggle_child_graph") {
            Self::toggle_child_graph_popup(state, engine, t);
            return true;
        }
        if commands.has("toggle_workflow_list") {
            Self::toggle_workflow_list_popup(state, t);
            return true;
        }
        if commands.has("find") {
            if super::surface_actions::held_for_draft(state, engine, t, "find") {
                return true;
            }
            // 터미널에서만 검색 팝업을 연다. 검색창이 이미 포커스를 받았으면 egui가 처리한다.
            // webview의 자체 find는 호스트로 전달하지 않으며 다른 비터미널도 여기서는 소비하지 않는다.
            // 탐색기는 자기 Find 바를 연다.
            return t.surface_id().is_some_and(|sid| {
                super::surface_actions::find_on(state, engine, sid, "find_open")
            });
        }
        false
    }

    #[allow(clippy::too_many_arguments)] // reason: keybinding dispatch context
    fn match_close_bindings(
        state: &mut crate::state::MainViewState,
        engine: &EngineRead<'_>,
        t: &CommandTarget,
        commands: NodeCommands<'_>,
        terminal_rect: crate::model::PhysicalRect,
        cells: CellGeometry,
    ) -> bool {
        if commands.has("close_workspace") {
            if t.find_workspace(engine).is_none() {
                return false;
            }
            super::close_target_workspace(state, engine, t);
            if !engine.workspaces().is_empty() {
                state.resize_all(
                    engine,
                    terminal_rect,
                    cells.w.value(),
                    cells.h.value(),
                    cells.scale_factor,
                );
            }
            return true;
        }
        if commands.has("close_pane") {
            if t.find_workspace(engine).is_none() {
                return false;
            }
            super::close_pane_action(state, engine, t);
            if !engine.workspaces().is_empty() {
                state.resize_all(
                    engine,
                    terminal_rect,
                    cells.w.value(),
                    cells.h.value(),
                    cells.scale_factor,
                );
            }
            return true;
        }
        if commands.has("close_surface") {
            if t.find_workspace(engine).is_none() {
                return false;
            }
            super::close_surface_action(state, engine, t);
            if !engine.workspaces().is_empty() {
                state.resize_all(
                    engine,
                    terminal_rect,
                    cells.w.value(),
                    cells.h.value(),
                    cells.scale_factor,
                );
            }
            return true;
        }
        false
    }

    fn match_focus_bindings(
        state: &mut crate::state::MainViewState,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        t: &CommandTarget,
        commands: NodeCommands<'_>,
    ) -> bool {
        if commands.has("focus_pane_next") {
            return state.move_pane_focus_in(engine, t, true);
        }
        if commands.has("focus_pane_prev") {
            return state.move_pane_focus_in(engine, t, false);
        }
        if commands.has("focus_surface_next") {
            return state.move_surface_focus_in(engine, t, false);
        }
        if commands.has("focus_surface_prev") {
            return state.move_surface_focus_in(engine, t, true);
        }
        false
    }

    pub(super) fn match_sidebar_bindings(
        state: &mut crate::state::MainViewState,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        commands: NodeCommands<'_>,
    ) -> bool {
        // 꺼진 바의 명령은 아무것도 하지 않고 키를 다음 처리자로 넘긴다.
        if commands.has("toggle_left_sidebar")
            && state.toggle_bar(engine.settings, tasty_bay_layout::BaySide::Left)
        {
            return true;
        }
        if commands.has("toggle_right_sidebar")
            && state.toggle_bar(engine.settings, tasty_bay_layout::BaySide::Right)
        {
            return true;
        }
        if commands.has("toggle_top_bar")
            && state.toggle_bar(engine.settings, tasty_bay_layout::BaySide::Top)
        {
            return true;
        }
        if commands.has("toggle_bottom_bar")
            && state.toggle_bar(engine.settings, tasty_bay_layout::BaySide::Bottom)
        {
            return true;
        }
        if engine.settings.general.workspace_categories_enabled
            && commands.has("toggle_categories_collapsed")
        {
            state.dispatch_intent(
                crate::intent::UiIntent::ToggleAllCategoriesCollapsed
                    .from_user_shortcut("toggle_categories_collapsed"),
            );
            return true;
        }
        false
    }

    #[allow(clippy::too_many_arguments)] // reason: keybinding dispatch context
    fn match_restore_quit_bindings(
        state: &mut crate::state::MainViewState,
        engine: &EngineRead<'_>,
        t: &CommandTarget,
        commands: NodeCommands<'_>,
        terminal_rect: crate::model::PhysicalRect,
        cells: CellGeometry,
        proxy: &winit::event_loop::EventLoopProxy<crate::AppEvent>,
    ) -> bool {
        if commands.has("restore_closed") {
            super::structure::restore_closed(state, engine, t, "restore_closed");
            state.resize_all(
                engine,
                terminal_rect,
                cells.w.value(),
                cells.h.value(),
                cells.scale_factor,
            );
            return true;
        }
        if commands.has("quit_immediate") {
            send_app_event(proxy, crate::AppEvent::Shutdown);
            return true;
        }
        if commands.has("quit_minimize") {
            send_app_event(proxy, crate::AppEvent::Minimize);
            return true;
        }
        if commands.has("quit") {
            send_app_event(proxy, crate::AppEvent::QuitRequested);
            return true;
        }
        false
    }

    fn match_convert_bindings(
        state: &mut crate::state::MainViewState,
        engine: &EngineRead<'_>,
        t: &CommandTarget,
        commands: NodeCommands<'_>,
    ) -> bool {
        if commands.has("open_explorer") {
            Self::open_explorer_tab(state, engine, t);
            return true;
        }
        if commands.has("convert_surface") {
            if super::surface_actions::held_for_draft(state, engine, t, "convert_surface") {
                return true;
            }
            let Some(sid) = t.surface_id() else {
                return false;
            };
            super::surface_actions::open_convert_popup(state, sid, "convert_surface");
            return true;
        }
        if commands.has("convert_to_explorer") {
            if super::surface_actions::held_for_draft(state, engine, t, "convert_to_explorer") {
                return true;
            }
            let Some(sid) = t.surface_id() else {
                return false;
            };
            super::surface_actions::convert_to_explorer(state, sid, "convert_to_explorer");
            return true;
        }
        false
    }

    /// 캡처가 끝나기 전 포커스가 바뀌어도 대상이 바뀌지 않도록 여기서 로컬/원격을 정해 큐에 넣는다.
    /// 실제 캡처는 App의 백그라운드 작업이 수행한다.
    fn match_capture_bindings(
        state: &mut crate::state::MainViewState,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        t: &CommandTarget,
        commands: NodeCommands<'_>,
        proxy: &winit::event_loop::EventLoopProxy<crate::AppEvent>,
    ) -> bool {
        for action in [
            "screenshot_queue_start",
            "screenshot_queue_paste_one",
            "screenshot_queue_paste_all",
        ] {
            if commands.has(action) {
                Self::queue_capture_command(state, engine, t, proxy, action);
                return true;
            }
        }
        if commands.has("screenshot_to_clipboard") {
            Self::queue_screenshot_to_clipboard(state, engine, t);
            return true;
        }
        false
    }

    #[allow(clippy::too_many_arguments)] // reason: keybinding dispatch context
    fn match_window_tab_bindings(
        state: &mut crate::state::MainViewState,
        engine: &EngineRead<'_>,
        t: &CommandTarget,
        commands: NodeCommands<'_>,
        terminal_rect: crate::model::PhysicalRect,
        cells: CellGeometry,
        proxy: &winit::event_loop::EventLoopProxy<crate::AppEvent>,
    ) -> bool {
        if commands.has("new_display_window") {
            state.dialogs.displays.pending = Some(crate::app::display::Request::New);
            return true;
        }
        if commands.has("display_windows") {
            crate::adapters::ui::popup::kinds::display_windows::open(state);
            return true;
        }
        if commands.has("new_window") {
            send_app_event(
                proxy,
                crate::AppEvent::CreateWindow(crate::app::event::WindowRequestOrigin::User, None),
            );
            return true;
        }
        if commands.has("close_active") {
            if t.find_workspace(engine).is_none() {
                return false;
            }
            super::close_active_action(state, engine, t);
            if !engine.workspaces().is_empty() {
                state.resize_all(
                    engine,
                    terminal_rect,
                    cells.w.value(),
                    cells.h.value(),
                    cells.scale_factor,
                );
            }
            return true;
        }
        if commands.has("next_tab") {
            return state.step_visible_tab_in(engine, t, true);
        }
        if commands.has("prev_tab") {
            return state.step_visible_tab_in(engine, t, false);
        }
        false
    }

    pub(super) fn match_rename_bindings(
        state: &mut crate::state::MainViewState,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        t: &CommandTarget,
        commands: NodeCommands<'_>,
    ) -> bool {
        if commands.has("rename_tab") {
            if t.draft.is_some() || t.find_tab(engine).is_none() {
                return false;
            }
            super::open_tab_rename(state, engine, t);
            return true;
        }
        if commands.has("pop_out_workspace") {
            if !state.display_window
                && let Some(ws) = t
                    .find_workspace(engine)
                    .filter(|ws| !ws.mirror || ws.is_saved_remote_row())
            {
                state.pop_out(tasty_core::IdKind::Workspace, ws.id);
            }
            return true;
        }
        if commands.has("move_workspace") || commands.has("move_workspace_here") {
            if let Some(ws) = t.find_workspace(engine).filter(|ws| !ws.mirror) {
                state.move_workspace_selection(engine, ws.id, commands.has("move_workspace_here"));
            }
            return true;
        }
        if commands.has("rename_workspace") {
            if let Some(ws) = t.find_workspace(engine) {
                let target = crate::state::RenameTarget::WorkspaceName {
                    workspace_id: ws.id,
                };
                crate::adapters::ui::menus::rename_popup::open(
                    state,
                    engine,
                    target,
                    ws.name.clone(),
                    |intent| intent.from_user_shortcut("rename_workspace"),
                );
                return true;
            }
            return false;
        }
        false
    }

    pub(super) fn match_explorer_bindings(
        state: &mut crate::state::MainViewState,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        t: &CommandTarget,
        commands: NodeCommands<'_>,
    ) -> bool {
        if super::focused_explorer_typing(state, engine) {
            return false;
        }
        if commands.has("explorer_refresh")
            && super::surface_actions::held_for_draft(state, engine, t, "explorer_refresh")
        {
            return true;
        }
        if commands.has("explorer_refresh") && target_explorer_surface_id(engine, t).is_some() {
            if let Some(sid) = target_explorer_surface_id(engine, t) {
                crate::adapters::ui::egui_panels::apply_explorer_action(
                    state,
                    engine,
                    sid,
                    crate::explorer_ui::ExplorerAction::Refresh,
                );
            }
            return true;
        }
        for action in [
            "explorer_toggle_preview",
            "explorer_toggle_hidden",
            "explorer_properties",
        ] {
            if commands.has(action)
                && (super::surface_actions::held_for_draft(state, engine, t, action)
                    || target_explorer_surface_id(engine, t).is_some())
            {
                super::explorer_view_shortcut(state, engine, t, action);
                return true;
            }
        }
        if commands.has("explorer_go_up")
            && super::surface_actions::held_for_draft(state, engine, t, "explorer_go_up")
        {
            return true;
        }
        if commands.has("explorer_go_up") && target_explorer_surface_id(engine, t).is_some() {
            if let Some(sid) = target_explorer_surface_id(engine, t) {
                crate::adapters::ui::egui_panels::apply_explorer_action(
                    state,
                    engine,
                    sid,
                    crate::explorer_ui::ExplorerAction::GoUp,
                );
            }
            return true;
        }
        if commands.has("explorer_focus_address")
            && (super::surface_actions::held_for_draft(state, engine, t, "explorer_focus_address")
                || super::html_focus_address_shortcut(state, engine, t))
        {
            return true;
        }
        for action in [
            "explorer_back",
            "explorer_forward",
            "explorer_new_folder",
            "explorer_new_file",
            "explorer_undo",
            "explorer_redo",
        ] {
            if commands.has(action)
                && super::surface_actions::held_for_draft(state, engine, t, action)
            {
                return true;
            }
        }
        for action in [
            "explorer_back",
            "explorer_forward",
            "explorer_focus_address",
        ] {
            if commands.has(action) && target_explorer_surface_id(engine, t).is_some() {
                super::explorer_nav_shortcut(state, engine, t, action);
                return true;
            }
        }
        for (action, folder) in [("explorer_new_folder", true), ("explorer_new_file", false)] {
            if commands.has(action) && target_explorer_surface_id(engine, t).is_some() {
                if let Some(sid) = target_explorer_surface_id(engine, t) {
                    state.start_explorer_create(engine, sid, None, folder);
                }
                return true;
            }
        }
        for action in ["explorer_undo", "explorer_redo"] {
            if commands.has(action) && target_explorer_surface_id(engine, t).is_some() {
                super::explorer_history_shortcut(state, engine, t, action);
                return true;
            }
        }
        false
    }

    fn match_preset_bindings(
        state: &mut crate::state::MainViewState,
        engine: &EngineRead<'_>,
        t: &CommandTarget,
        commands: NodeCommands<'_>,
    ) -> bool {
        if commands.has("toggle_command_palette") {
            state.dispatch_intent(
                UiIntent::TogglePopup(
                    crate::intent::OpenRequest::new(
                        crate::adapters::ui::popup::kinds::command_palette::COMMAND_PALETTE_POPUP_ID,
                        crate::model::popup_kind::PopupScope::Window,
                    )
                    .centered()
                    .focused(),
                )
                .from_user_shortcut("toggle_command_palette"),
            );
            return true;
        }
        if commands.has("apply_workspace_preset") {
            Self::open_preset_apply_popup(state, engine, PresetApplyScope::Workspace, t);
            return true;
        }
        if commands.has("apply_tab_preset") {
            Self::open_preset_apply_popup(state, engine, PresetApplyScope::Tab, t);
            return true;
        }
        if commands.has("apply_pane_preset") {
            Self::open_preset_apply_popup(state, engine, PresetApplyScope::Pane, t);
            return true;
        }
        false
    }

    fn match_copy_rename_bindings(
        state: &mut crate::state::MainViewState,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        t: &CommandTarget,
        commands: NodeCommands<'_>,
    ) -> bool {
        if commands.has("enter_copy_mode") {
            if super::surface_actions::held_for_draft(state, engine, t, "enter_copy_mode") {
                return true;
            }
            state.dialogs.pending_enter_copy_mode = true;
            return true;
        }
        if commands.has("rename_workspace_subtitle") {
            if let Some(ws) = t.find_workspace(engine) {
                let target = crate::state::RenameTarget::WorkspaceSubtitle {
                    workspace_id: ws.id,
                };
                crate::adapters::ui::menus::rename_popup::open(
                    state,
                    engine,
                    target,
                    ws.subtitle.clone(),
                    |intent| intent.from_user_shortcut("rename_workspace_subtitle"),
                );
                return true;
            }
            return false;
        }
        false
    }

    fn match_tools_menu_bindings(
        state: &mut crate::state::MainViewState,
        engine: &EngineRead<'_>,
        t: &CommandTarget,
        commands: NodeCommands<'_>,
    ) -> bool {
        use crate::adapters::ui::popup;
        if commands.has("open_port_scanner") {
            Self::open_tool_popup(
                state,
                popup::kinds::port_scanner::PORT_SCANNER_POPUP_ID,
                "open_port_scanner",
            );
            return true;
        }
        if commands.has("open_remote_tool") {
            Self::open_tool_popup(
                state,
                popup::kinds::remote_tool::REMOTE_TOOL_POPUP_ID,
                "open_remote_tool",
            );
            return true;
        }
        if commands.has("open_preset_window") {
            Self::open_preset_window(state);
            return true;
        }
        if commands.has("open_tutorial") {
            Self::open_tool_popup(
                state,
                crate::adapters::ui::tutorial::topic_popup::TUTORIAL_TOPICS_POPUP_ID,
                "open_tutorial",
            );
            return true;
        }
        if commands.has("open_file_picker") {
            Self::open_file_picker_tool(state, engine, t);
            return true;
        }
        false
    }

    /// 메뉴와 단축키·팔레트가 같은 위치와 포커스 규칙으로 도구 팝업을 연다.
    pub(crate) fn open_tool_popup(
        state: &mut crate::state::MainViewState,
        popup_id: &'static str,
        action: &'static str,
    ) {
        state.dispatch_intent(
            UiIntent::OpenPopup(
                crate::intent::OpenRequest::new(
                    popup_id,
                    crate::model::popup_kind::PopupScope::Window,
                )
                .centered()
                .focused(),
            )
            .from_user_shortcut(action),
        );
    }

    pub(crate) fn open_preset_window(state: &mut crate::state::MainViewState) {
        state.dialogs.pending_open_preset_window = true;
    }

    /// 로컬/원격 대상 정보를 준비해야 하므로 팝업 ID만 보내지 않고 메뉴와 같은 열기 함수를 쓴다.
    pub(crate) fn open_file_picker_tool(
        state: &mut crate::state::MainViewState,
        engine: &EngineRead<'_>,
        t: &CommandTarget,
    ) {
        let Some(workspace) = t.workspace_index(engine) else {
            return;
        };
        crate::adapters::ui::menus::file_open_tool::open_at(
            state,
            engine,
            t.surface_id(),
            t.pane,
            workspace,
        );
    }

    /// 탐색기는 파일 선택 팝업 없이 새 탭을 연다. 경로가 없으면 홈을 사용한다.
    /// 사용자 단축키는 새 탭을 선택하며 에이전트의 탭 생성과 구별한다(docs/design/policies/focus.md).
    pub(crate) fn open_explorer_tab(
        state: &mut crate::state::MainViewState,
        engine: &EngineRead<'_>,
        t: &CommandTarget,
    ) {
        super::structure::new_tab(
            state,
            engine,
            t,
            Some("explorer".to_string()),
            serde_json::json!({}),
            "open_explorer",
        );
    }

    pub(crate) fn toggle_child_graph_popup(
        state: &mut crate::state::MainViewState,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        t: &CommandTarget,
    ) {
        let Some(sid) = t.surface_id() else {
            tracing::warn!("cannot open child graph without a focused surface");
            return;
        };
        state.dispatch_intent(
            UiIntent::TogglePopup(crate::adapters::ui::popup::child_graph::request(
                sid,
                engine.settings.child_graph.show_full_tree,
            ))
            .from_user_shortcut("toggle_child_graph"),
        );
    }

    /// 명령 대상 workspace에 연결한다. 다른 workspace로 가면 숨고 돌아오면 다시 보인다.
    pub(crate) fn toggle_workflow_list_popup(
        state: &mut crate::state::MainViewState,
        t: &CommandTarget,
    ) {
        let Some(workspace_id) = t.workspace else {
            return;
        };
        state.dispatch_intent(
            UiIntent::TogglePopup(
                crate::intent::OpenRequest::new(
                    crate::adapters::ui::popup::kinds::workflow_list::WORKFLOW_LIST_POPUP_ID,
                    crate::adapters::ui::popup::PopupScope::Workspace(workspace_id),
                )
                .centered()
                .focused(),
            )
            .from_user_shortcut("toggle_workflow_list"),
        );
    }

    pub(super) fn queue_capture_command(
        state: &crate::state::MainViewState,
        engine: &EngineRead<'_>,
        target: &CommandTarget,
        proxy: &winit::event_loop::EventLoopProxy<crate::AppEvent>,
        action: &str,
    ) {
        use crate::app::screenshot::screenshot_queue::run::PasteMode;
        if target.draft.is_some() {
            return;
        }
        let mode = match action {
            "screenshot_queue_start" => None,
            "screenshot_queue_paste_one" => Some(PasteMode::One),
            "screenshot_queue_paste_all" => Some(PasteMode::All),
            _ => return,
        };
        let paste = match mode {
            None => None,
            Some(mode) => {
                let Some(target) = target.surface_id().and_then(|sid| {
                    crate::runtime::surfaces::surface_binding::SurfaceBinding::capture(engine, sid)
                }) else {
                    return;
                };
                Some((mode, target))
            }
        };
        send_app_event(
            proxy,
            crate::AppEvent::ScreenshotQueueCommand {
                origin: state.webview_identity.clone(),
                paste,
            },
        );
    }

    pub(crate) fn queue_screenshot_to_clipboard(
        state: &mut crate::state::MainViewState,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        t: &CommandTarget,
    ) {
        // 초안에는 아직 surface 가 없다. 생성 뒤 찍으면 사용자가 보지 않은 화면이 된다.
        if let Some(draft) = t.draft {
            tracing::info!(
                "screenshot_to_clipboard ignored: pending attach draft {} is selected",
                draft.0
            );
            return;
        }
        let mirror_ws_id = t.surface_id().and_then(|sid| {
            let (idx, _pane_id) = engine.find_workspace_index_for_surface(sid)?;
            let ws = engine.workspace_at(idx)?;
            ws.mirror.then_some(ws.id)
        });
        let target = t.surface_id().and_then(|surface| {
            crate::runtime::surfaces::surface_binding::SurfaceBinding::capture(engine, surface)
        });
        state.dispatch_intent(
            crate::intent::Intent::Engine(crate::app::engine_action::EngineAction::Screenshot {
                target,
                mirror_workspace: mirror_ws_id,
                view: state.webview_identity.clone(),
                destination:
                    crate::app::screenshot::screenshot_capture::CaptureDestination::Clipboard,
            })
            .from_user_shortcut("screenshot"),
        );
    }

    /// 프리셋 적용 팝업을 연다. 워크스페이스 프리셋은 창 범위, 탭·pane 프리셋은 명령 대상 탭·pane 의 범위다.
    pub(crate) fn open_preset_apply_popup(
        state: &mut crate::state::MainViewState,
        engine: &EngineRead<'_>,
        scope: PresetApplyScope,
        t: &CommandTarget,
    ) {
        use crate::adapters::ui::popup::kinds::preset_apply;
        use tasty_presets::PresetKind;
        let (kind, action) = match scope {
            PresetApplyScope::Workspace => {
                state
                    .dialogs
                    .preset_picker_selection
                    .clear(tasty_presets::PresetKind::Workspace);
                state.dispatch_intent(
                    UiIntent::OpenPopup(
                        crate::intent::OpenRequest::new(
                            preset_apply::APPLY_WORKSPACE_POPUP_ID,
                            crate::model::popup_kind::PopupScope::Window,
                        )
                        .centered()
                        .focused(),
                    )
                    .from_user_shortcut("apply_workspace_preset"),
                );
                return;
            }
            PresetApplyScope::Tab => (PresetKind::Tab, "apply_tab_preset"),
            PresetApplyScope::Pane => (PresetKind::Pane, "apply_pane_preset"),
        };
        if let (PresetKind::Tab, Some(draft)) = (kind, t.draft) {
            // 초안 뒤의 기존 탭은 사용자가 보고 있는 탭이 아니다.
            tracing::info!(
                "apply_tab_preset ignored: pending attach draft {} is selected",
                draft.0
            );
            return;
        }
        let target = match kind {
            PresetKind::Tab => t.tab.map(preset_apply::PresetApplyTarget::Tab),
            _ => t.pane.map(preset_apply::PresetApplyTarget::Pane),
        };
        let Some(target) = target else {
            tracing::warn!("{kind:?} preset popup not opened: the command has no target");
            return;
        };
        preset_apply::open_for_target(state, engine, target, |intent| {
            intent.from_user_shortcut(action)
        });
    }
}

#[cfg(test)]
mod missing_target_tests {
    use super::*;
    use crate::adapters::ui::input::key_level::KeyLevel;
    use crate::adapters::ui::input::shortcuts::captured::HostCommands;
    use winit::keyboard::{Key, ModifiersState, NamedKey};

    #[test]
    fn a_binding_without_its_target_does_not_consume_the_key() {
        let (mut state, session) =
            crate::state::tests::test_state_from_model(crate::state::tests::test_model(vec![]));
        let read = session.read();
        let target = CommandTarget::default();
        for (action, level) in [
            ("rename_tab", KeyLevel::Tab),
            ("rename_workspace", KeyLevel::Workspace),
            ("rename_workspace_subtitle", KeyLevel::Workspace),
            ("convert_surface", KeyLevel::Surface),
            ("convert_to_explorer", KeyLevel::Surface),
        ] {
            let mut kb = crate::settings::KeybindingSettings::default();
            assert!(kb.add_binding(action, "ctrl+f12".into()));
            let commands = HostCommands::capture(
                &kb,
                Default::default(),
                true,
                &Key::Named(NamedKey::F12),
                ModifiersState::CONTROL,
            );
            let node = commands.at(level);
            assert!(node.has(action), "{action}");
            let acted = match action {
                "rename_workspace_subtitle" => {
                    MainView::match_copy_rename_bindings(&mut state, &read, &target, node)
                }
                "rename_workspace" | "rename_tab" => {
                    MainView::match_rename_bindings(&mut state, &read, &target, node)
                }
                _ => MainView::match_convert_bindings(&mut state, &read, &target, node),
            };
            assert!(!acted, "{action}");
        }
    }
}
