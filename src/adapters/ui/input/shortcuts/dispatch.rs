//! 단축키와 명령 팔레트의 액션 실행.

use super::captured::NodeCommands;
use crate::adapters::ui::input::key_level::KeyLevel;
use crate::runtime::engine::engine_read::EngineRead;

use crate::intent::RefreshTrigger;
use crate::view::main::MainView;

use super::copy_paste::ExplorerAction;
use super::keybinding::PresetApplyScope;
use super::surface_actions;
use super::zoom::ZoomAction;

/// `&mut self` 가 필요해 match 뒤로 미루는 팔레트 액션.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeferredPaletteAction {
    Copy,
    Cut,
    Paste,
    Explorer(ExplorerAction),
}

impl DeferredPaletteAction {
    /// 플러그인 입력칸에 보낼 수 있는 편집 명령이면 그 편집.
    fn edit(self) -> Option<crate::adapters::ui::input::edit_key::EditKey> {
        use crate::adapters::ui::input::edit_key::EditKey;
        match self {
            Self::Copy => Some(EditKey::Copy),
            Self::Cut => Some(EditKey::Cut),
            Self::Paste => Some(EditKey::Paste),
            Self::Explorer(_) => None,
        }
    }
}

use super::keybinding::CellGeometry;
use super::{send_app_event, target_explorer_surface_id};
use crate::state::focusing::command_target::CommandTarget;

impl MainView {
    /// KeybindingSettings의 field_id로 액션을 실행한다. 알 수 없는 ID는 false다.
    /// 현재 명령 팔레트가 호출하며 에이전트 IPC에는 노출하지 않는다.
    #[allow(clippy::cognitive_complexity)] // complexity-exempt: action_id 문자열→액션 평면 match 디스패치 — 단축키와 1:1, arm 나열
    pub(crate) fn dispatch_action_by_id(
        &mut self,
        engine: &EngineRead<'_>,
        action_id: &str,
        target: &CommandTarget,
    ) -> bool {
        use tasty_model::SplitDirection;

        if !crate::state::display::action_available_in(self.state.display_window, action_id) {
            return false;
        }
        // 대상 surface가 WebView면 편집 액션은 그 페이지의 포커스 대상에만 실행한다.
        if let Some(action) = crate::webview::WebViewEditAction::from_field_id(action_id) {
            if target
                .surface_id()
                .is_some_and(|sid| self.run_webview_edit_on(engine, sid, action))
            {
                return true;
            }
            // 페이지 실행 취소·다시 실행은 WebView 밖에 대상이 없다. 알 수 없는 ID 경고로 남기지 않는다.
            use crate::webview::WebViewEditAction::{Redo, Undo};
            if matches!(action, Undo | Redo) {
                return false;
            }
        }

        // 입력 때 정한 대상이 그 사이 사라졌으면 다른 대상으로 넘기지 않는다.
        if super::command_target_gone(&self.state, engine, action_id, target) {
            return true;
        }

        let terminal_rect = self.compute_terminal_rect();
        let cell_w = self.base.gpu.cell_width();
        let cell_h = self.base.gpu.cell_height();
        let scale_factor = self.base.gpu.scale_factor();
        let proxy = self.proxy.clone();
        let proxy = &proxy;
        let mut pending_copy_text: Option<String> = None;
        let mut pending_copy_scope: Option<u32> = None;
        // state/engine 차용이 끝난 뒤 clipboard/selection 액션을 실행하도록 모아 둔다.
        let mut deferred: Option<DeferredPaletteAction> = None;
        let state = &mut self.state;

        match action_id {
            "new_workspace" => {
                super::new_workspace_action(state, engine, target);
                state.resize_all(engine, terminal_rect, cell_w, cell_h, scale_factor);
            }
            "new_tab" => {
                super::structure::new_terminal_tab(state, engine, target, "new_tab");
                state.resize_all(engine, terminal_rect, cell_w, cell_h, scale_factor);
            }
            "split_pane_vertical" => {
                super::structure::split_pane(
                    state,
                    engine,
                    target,
                    SplitDirection::Vertical,
                    "split_pane_vertical",
                );
                state.resize_all(engine, terminal_rect, cell_w, cell_h, scale_factor);
            }
            "split_pane_horizontal" => {
                super::structure::split_pane(
                    state,
                    engine,
                    target,
                    SplitDirection::Horizontal,
                    "split_pane_horizontal",
                );
                state.resize_all(engine, terminal_rect, cell_w, cell_h, scale_factor);
            }
            "split_surface_vertical" => {
                super::structure::split_surface(
                    state,
                    engine,
                    target,
                    SplitDirection::Vertical,
                    "split_surface_vertical",
                );
                state.resize_all(engine, terminal_rect, cell_w, cell_h, scale_factor);
            }
            "split_surface_horizontal" => {
                super::structure::split_surface(
                    state,
                    engine,
                    target,
                    SplitDirection::Horizontal,
                    "split_surface_horizontal",
                );
                state.resize_all(engine, terminal_rect, cell_w, cell_h, scale_factor);
            }
            "toggle_settings" => {
                send_app_event(proxy, crate::AppEvent::OpenSettings);
            }
            "open_accounts" => {
                send_app_event(proxy, crate::AppEvent::OpenAccounts);
            }
            "toggle_notifications" => {
                crate::adapters::ui::notices::notification::toggle_from_shortcut(
                    state,
                    "toggle_notifications",
                );
            }
            "fullscreen_stage_exit" => {
                // 키 경로는 앞단에서 닫지만 팔레트도 같은 액션 ID로 종료할 수 있어야 한다.
                state.close_fullscreen_stage();
            }
            "toggle_left_sidebar" => {
                state.toggle_bar(engine.settings, tasty_bay_layout::BaySide::Left);
            }
            "toggle_right_sidebar" => {
                state.toggle_bar(engine.settings, tasty_bay_layout::BaySide::Right);
            }
            "toggle_top_bar" => {
                state.toggle_bar(engine.settings, tasty_bay_layout::BaySide::Top);
            }
            "toggle_bottom_bar" => {
                state.toggle_bar(engine.settings, tasty_bay_layout::BaySide::Bottom);
            }
            "toggle_categories_collapsed" => {
                if engine.settings.general.workspace_categories_enabled {
                    state.dispatch_intent(
                        crate::intent::UiIntent::ToggleAllCategoriesCollapsed
                            .from_user_shortcut("toggle_categories_collapsed"),
                    );
                }
            }
            "close_workspace" => {
                super::close_target_workspace(state, engine, target);
                if engine.workspaces().is_empty() {
                    self.request_close();
                } else {
                    self.state
                        .resize_all(engine, terminal_rect, cell_w, cell_h, scale_factor);
                }
                return true;
            }
            "close_pane" => {
                super::close_pane_action(state, engine, target);
                if engine.workspaces().is_empty() {
                    self.request_close();
                } else {
                    self.state
                        .resize_all(engine, terminal_rect, cell_w, cell_h, scale_factor);
                }
                return true;
            }
            "close_surface" => {
                super::close_surface_action(state, engine, target);
                if engine.workspaces().is_empty() {
                    self.request_close();
                } else {
                    self.state
                        .resize_all(engine, terminal_rect, cell_w, cell_h, scale_factor);
                }
                return true;
            }
            "close_active" => {
                super::close_active_action(state, engine, target);
                if engine.workspaces().is_empty() {
                    self.request_close();
                } else {
                    self.state
                        .resize_all(engine, terminal_rect, cell_w, cell_h, scale_factor);
                }
                return true;
            }
            "focus_pane_next" => return state.move_pane_focus_in(engine, target, true),
            "focus_pane_prev" => return state.move_pane_focus_in(engine, target, false),
            "focus_surface_next" => return state.move_surface_focus_in(engine, target, false),
            "focus_surface_prev" => return state.move_surface_focus_in(engine, target, true),
            "next_tab" => return state.step_visible_tab_in(engine, target, true),
            "prev_tab" => return state.step_visible_tab_in(engine, target, false),
            "restore_closed" => {
                super::structure::restore_closed(state, engine, target, "restore_closed");
                state.resize_all(engine, terminal_rect, cell_w, cell_h, scale_factor);
            }
            "quit" => send_app_event(proxy, crate::AppEvent::QuitRequested),
            "quit_immediate" => send_app_event(proxy, crate::AppEvent::Shutdown),
            "quit_minimize" => send_app_event(proxy, crate::AppEvent::Minimize),
            "new_display_window" => {
                state.dialogs.displays.pending = Some(crate::app::display::Request::New)
            }
            "display_windows" => crate::adapters::ui::popup::kinds::display_windows::open(state),
            "new_window" => send_app_event(
                proxy,
                crate::AppEvent::CreateWindow(crate::app::event::WindowRequestOrigin::User, None),
            ),
            "find" => {
                // 터미널 검색만 처리한다. 다른 종류의 자체 검색을 빈 터미널 검색창으로 가리지 않는다.
                // 탐색기는 자기 Find 바를 연다.
                if let Some(sid) = target.surface_id() {
                    surface_actions::find_on(state, engine, sid, "find");
                }
            }
            "open_explorer" => Self::open_explorer_tab(state, engine, target),
            "convert_surface" => {
                if let Some(sid) = target.surface_id() {
                    surface_actions::open_convert_popup(state, sid, "convert_surface");
                }
            }
            "convert_to_explorer" => {
                if let Some(sid) = target.surface_id() {
                    surface_actions::convert_to_explorer(state, sid, "convert_to_explorer");
                }
            }
            "rename_tab" => super::open_tab_rename(state, engine, target),
            "pop_out_workspace" => {
                if !state.display_window
                    && let Some(ws) = target
                        .find_workspace(engine)
                        .filter(|ws| !ws.mirror || ws.is_saved_remote_row())
                {
                    state.pop_out(tasty_core::IdKind::Workspace, ws.id);
                }
            }
            "move_workspace" | "move_workspace_here" => {
                if let Some(ws) = target.find_workspace(engine).filter(|ws| !ws.mirror) {
                    state.move_workspace_selection(
                        engine,
                        ws.id,
                        action_id == "move_workspace_here",
                    );
                }
            }
            "rename_workspace" => {
                if let Some(ws) = target.find_workspace(engine) {
                    let rename = crate::state::RenameTarget::WorkspaceName {
                        workspace_id: ws.id,
                    };
                    crate::adapters::ui::menus::rename_popup::open(
                        state,
                        engine,
                        rename,
                        ws.name.clone(),
                        |intent| intent.from_user_shortcut("rename_workspace"),
                    );
                }
            }
            "rename_workspace_subtitle" => {
                if let Some(ws) = target.find_workspace(engine) {
                    let rename = crate::state::RenameTarget::WorkspaceSubtitle {
                        workspace_id: ws.id,
                    };
                    crate::adapters::ui::menus::rename_popup::open(
                        state,
                        engine,
                        rename,
                        ws.subtitle.clone(),
                        |intent| intent.from_user_shortcut("rename_workspace_subtitle"),
                    );
                }
            }
            "select_all" => {
                if let Some(sid) = target_explorer_surface_id(engine, target)
                    && let Some(view) = state.explorer_views.get_mut(sid)
                {
                    view.select_all();
                }
            }
            "enter_copy_mode" => {
                state.dialogs.pending_enter_copy_mode = true;
            }
            "copy_path" => {
                if let Some(sid) = target_explorer_surface_id(engine, target) {
                    pending_copy_text = state
                        .explorer_views
                        .get(sid)
                        .and_then(|v| v.selected_paths_text());
                    if pending_copy_text.is_some() {
                        pending_copy_scope = Some(sid);
                    }
                }
            }
            "viewer_prev" | "viewer_next" => {
                super::file_step(state, engine, target, action_id);
            }
            "refresh" => {
                super::request_target_surface_refresh(
                    state,
                    engine,
                    target,
                    crate::intent::RefreshTrigger::Palette,
                );
            }
            "explorer_refresh" => {
                if let Some(sid) = target_explorer_surface_id(engine, target) {
                    crate::adapters::ui::egui_panels::apply_explorer_action(
                        state,
                        engine,
                        sid,
                        crate::explorer_ui::ExplorerAction::Refresh,
                    );
                }
            }
            "explorer_go_up" => {
                if let Some(sid) = target_explorer_surface_id(engine, target) {
                    crate::adapters::ui::egui_panels::apply_explorer_action(
                        state,
                        engine,
                        sid,
                        crate::explorer_ui::ExplorerAction::GoUp,
                    );
                }
            }
            "explorer_back" | "explorer_forward" | "explorer_focus_address" => {
                let html = action_id == "explorer_focus_address"
                    && super::html_focus_address_shortcut(state, engine, target);
                if !html {
                    super::explorer_nav_shortcut(state, engine, target, action_id);
                }
            }
            "explorer_toggle_preview" | "explorer_toggle_hidden" | "explorer_properties" => {
                super::explorer_view_shortcut(state, engine, target, action_id);
            }
            "explorer_rename" => {
                deferred = Some(DeferredPaletteAction::Explorer(ExplorerAction::Rename))
            }
            "explorer_trash" => {
                deferred = Some(DeferredPaletteAction::Explorer(ExplorerAction::Trash))
            }
            "explorer_new_folder" | "explorer_new_file" => {
                if let Some(sid) = target_explorer_surface_id(engine, target) {
                    state.start_explorer_create(
                        engine,
                        sid,
                        None,
                        action_id == "explorer_new_folder",
                    );
                }
            }
            "explorer_undo" | "explorer_redo" => {
                super::explorer_history_shortcut(state, engine, target, action_id);
            }
            "toggle_child_graph" => Self::toggle_child_graph_popup(state, engine, target),
            "toggle_workflow_list" => Self::toggle_workflow_list_popup(state, target),
            "open_port_scanner" => Self::open_tool_popup(
                state,
                crate::adapters::ui::popup::kinds::port_scanner::PORT_SCANNER_POPUP_ID,
                "open_port_scanner",
            ),
            "open_remote_tool" => Self::open_tool_popup(
                state,
                crate::adapters::ui::popup::kinds::remote_tool::REMOTE_TOOL_POPUP_ID,
                "open_remote_tool",
            ),
            "open_tutorial" => Self::open_tool_popup(
                state,
                crate::adapters::ui::tutorial::topic_popup::TUTORIAL_TOPICS_POPUP_ID,
                "open_tutorial",
            ),
            "open_preset_window" => Self::open_preset_window(state),
            "open_file_picker" => Self::open_file_picker_tool(state, engine, target),
            "screenshot_to_clipboard"
            | "screenshot_queue_start"
            | "screenshot_queue_frozen"
            | "screenshot_queue_paste_one"
            | "screenshot_queue_paste_all" => {
                Self::queue_capture_command(state, engine, target, proxy, action_id)
            }
            "apply_workspace_preset" => {
                Self::open_preset_apply_popup(state, engine, PresetApplyScope::Workspace, target);
            }
            "apply_tab_preset" => {
                Self::open_preset_apply_popup(state, engine, PresetApplyScope::Tab, target)
            }
            "apply_pane_preset" => {
                Self::open_preset_apply_popup(state, engine, PresetApplyScope::Pane, target)
            }
            "zoom_in" => {
                Self::apply_zoom(
                    state,
                    engine,
                    ZoomAction::In,
                    target,
                    RefreshTrigger::Palette,
                );
            }
            "zoom_out" => {
                Self::apply_zoom(
                    state,
                    engine,
                    ZoomAction::Out,
                    target,
                    RefreshTrigger::Palette,
                );
            }
            "zoom_reset" => {
                Self::apply_zoom(
                    state,
                    engine,
                    ZoomAction::Reset,
                    target,
                    RefreshTrigger::Palette,
                );
            }
            "copy" => deferred = Some(DeferredPaletteAction::Copy),
            "cut" => deferred = Some(DeferredPaletteAction::Cut),
            "paste" => deferred = Some(DeferredPaletteAction::Paste),
            "minimize_window" => {
                crate::shortcuts::send_app_event(
                    &self.proxy,
                    crate::AppEvent::MinimizeWindow(self.base.winit.id()),
                );
            }
            "maximize_window" => {
                let maximized = self.base.winit.is_maximized();
                self.base.winit.set_maximized(!maximized);
            }
            "close_window" => {
                send_app_event(proxy, crate::AppEvent::CloseWindow(self.base.winit.id()));
            }
            other => {
                tracing::warn!("dispatch_action_by_id: unknown action '{other}'");
                return false;
            }
        }
        // 편집 대상은 입력 때 정한 surface 다. 실행할 때 포커스를 다시 읽지 않는다.
        let sid = target.surface_id();
        // 회신을 약속한 플러그인 surface 의 편집은 그 플러그인에 요청으로 보내고 아래 경로를 타지 않는다.
        let deferred = deferred.filter(|action| {
            !action
                .edit()
                .is_some_and(|edit| self.ask_plugin_surface_palette_edit(engine, edit, sid))
        });
        // 키 경로와 같은 순서: 복사는 선택 텍스트→탐색기 파일, 붙여넣기는 탐색기→터미널이다.
        match deferred {
            Some(DeferredPaletteAction::Copy) => {
                if !self.run_copy_on(engine, sid) {
                    self.run_explorer_action_on(engine, ExplorerAction::CopyFiles, sid);
                }
            }
            Some(DeferredPaletteAction::Cut) => {
                self.run_explorer_action_on(engine, ExplorerAction::CutFiles, sid);
            }
            Some(DeferredPaletteAction::Paste) => {
                let pasted = self.run_explorer_action_on(engine, ExplorerAction::PasteFiles, sid);
                if !pasted {
                    self.run_paste_on(engine, sid);
                }
            }
            Some(DeferredPaletteAction::Explorer(action)) => {
                self.run_explorer_action_on(engine, action, sid);
            }
            None => {}
        }
        // 키 경로의 after_shortcut_consumed와 같이 진입 요청을 이 실행 안에서 소비한다.
        self.try_enter_vi_copy_mode(engine);
        if let Some(text) = pending_copy_text {
            let scope = pending_copy_scope
                .map(crate::adapters::ui::ToastScope::Surface)
                .unwrap_or(crate::adapters::ui::ToastScope::Window);
            self.copy_text(
                &text,
                false,
                crate::clipboard::copy::CopyToast::CopiedPath,
                Vec::new(),
                scope,
            );
        }
        self.base.state.dirty = true;
        true
    }

    /// 사용자 스크립트를 읽어 App의 Lua 워커에 실행을 요청한다.
    /// 등록이 없거나 파일을 못 읽어도 매칭된 키는 소비해 다른 액션으로 넘어가지 않게 한다.
    fn dispatch_script_shortcut(
        &mut self,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        script_id: &str,
    ) {
        let Some(entry) = engine.settings.scripts.get(script_id) else {
            tracing::warn!(
                target: "tasty_lua",
                "script shortcut matched but script '{script_id}' not registered — ignoring"
            );
            self.toast_script_failure(
                script_id,
                &crate::hooks::lua_runs::ShortcutFailure::NotRegistered,
            );
            return;
        };
        let path = entry.path.clone();
        let name = if entry.name.is_empty() {
            path.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| script_id.to_owned())
        } else {
            entry.name.clone()
        };
        let stored_hash = entry.sha256.clone();
        if self.state.script_reads.len() < 8 {
            self.state
                .script_reads
                .push_back(crate::app::files::local_reads::PendingScript {
                    script_id: script_id.to_owned(),
                    name,
                    stored_hash,
                    query: crate::app::files::local_reads::script(path),
                });
        } else {
            tracing::warn!("script read queue is full");
            self.toast_script_failure(
                &name,
                &crate::hooks::lua_runs::ShortcutFailure::ReadQueueFull,
            );
        }
    }

    fn toast_script_failure(
        &mut self,
        name: &str,
        failure: &crate::hooks::lua_runs::ShortcutFailure<'_>,
    ) {
        self.state.toasts.push(
            crate::hooks::lua_runs::shortcut_failure_text(name, failure),
            crate::adapters::ui::ToastKind::Error,
            crate::adapters::ui::ToastScope::Window,
        );
        self.base.state.dirty = true;
    }

    /// 전역 단축키(`handle_keybinding_shortcuts`)만 `target` 에 처리한다. 마지막 workspace 를 닫았으면 창
    /// 닫기를 요청한다.
    pub(crate) fn run_keybinding_shortcuts(
        &mut self,
        engine: &EngineRead<'_>,
        commands: NodeCommands<'_>,
        target: &CommandTarget,
    ) -> bool {
        let cells = CellGeometry {
            w: tasty_model::PhysicalPx(self.base.gpu.cell_width()),
            h: tasty_model::PhysicalPx(self.base.gpu.cell_height()),
            scale_factor: self.base.gpu.scale_factor(),
        };
        let terminal_rect = self.compute_terminal_rect();
        if !Self::handle_keybinding_shortcuts(
            &mut self.state,
            engine,
            commands,
            target,
            terminal_rect,
            cells,
            &self.proxy,
        ) {
            return false;
        }
        if engine.workspaces().is_empty() {
            self.request_close();
        }
        self.base.state.dirty = true;
        true
    }

    /// `edit_judged`이면 이 키의 편집(복사·잘라내기·붙여넣기) 판정이 이미 끝나 넘긴 키다. 편집 바인딩은
    /// 다시 고르지 않고 그 밖의 바인딩만 판정한다. 복사를 고른 키도 같다: 복사가 아무것도 하지 않았으면 같은 키의
    /// 붙여넣기로 넘어가지 않고 원래 키를 넘긴다.
    pub(crate) fn run_node_host_binding(
        &mut self,
        engine: &EngineRead<'_>,
        commands: NodeCommands<'_>,
        edit_judged: bool,
        target: &CommandTarget,
    ) -> bool {
        let picks_copy =
            !edit_judged && commands.level == KeyLevel::Surface && commands.has("copy");
        // 최소화한 surface 의 본문 갈래(복사·탐색기 키)는 건너뛰고 창 단위 단축키 판정으로 내려간다.
        let body = !super::copy_paste::body_hidden(engine, target.surface_id());
        if commands.level == KeyLevel::Surface {
            if !edit_judged
                && let Some(sid) = target.surface_id()
                && let Some(action) = super::webview_edit::webview_edit_order()
                    .find(|action| commands.has(action.field_id()))
                && self.run_webview_edit_on(engine, sid, action)
            {
                return true;
            }
            if body
                && !edit_judged
                && commands.has("copy")
                && self.run_copy_on(engine, target.surface_id())
            {
                return true;
            }
            if body && self.handle_explorer_shortcut(engine, commands, edit_judged, target) {
                self.base.state.dirty = true;
                return true;
            }
        }
        self.run_target_shortcuts(engine, commands, target, !edit_judged && !picks_copy)
    }

    pub(crate) fn handle_received_shortcut(
        &mut self,
        engine: &EngineRead<'_>,
        ev: &crate::webview::WebViewKeyEvent,
        target: &CommandTarget,
        level: KeyLevel,
    ) -> bool {
        self.run_target_shortcuts(engine, ev.commands.actions.at(level), target, false)
    }

    fn run_target_shortcuts(
        &mut self,
        engine: &EngineRead<'_>,
        commands: NodeCommands<'_>,
        target: &CommandTarget,
        paste: bool,
    ) -> bool {
        if let Some(action) = commands.window_control()
            && self.dispatch_action_by_id(engine, action, target)
        {
            return true;
        }
        if self.run_keybinding_shortcuts(engine, commands, target) {
            return true;
        }
        if !self.state.display_window
            && let Some(slot) = commands.sub_event()
        {
            if !self.sub_targets.is_empty() {
                crate::shortcuts::send_app_event(
                    &self.proxy,
                    crate::AppEvent::SubEvent(slot.clone(), self.sub_targets.clone()),
                );
            }
            return true;
        }
        if let Some(id) = commands.script_id() {
            self.dispatch_script_shortcut(engine, id);
            self.base.state.dirty = true;
            return true;
        }
        if let Some(numeric) = commands.numeric() {
            let proxy = &self.proxy;
            let mut focus_window = |window| {
                send_app_event(proxy, crate::AppEvent::FocusMainWindow(window));
            };
            if !numeric.apply(&mut self.state, engine, target, &mut focus_window) {
                return false;
            }
            if engine.workspaces().is_empty() {
                self.request_close();
            }
            self.base.state.dirty = true;
            return true;
        }
        if paste && commands.has("paste") && self.run_paste_on(engine, target.surface_id()) {
            return true;
        }
        if commands.level == KeyLevel::Surface
            && let Some(action) = super::zoom::ZoomAction::from_commands(commands)
            && Self::apply_zoom(
                &mut self.state,
                engine,
                action,
                target,
                crate::intent::RefreshTrigger::Shortcut,
            )
        {
            self.base.state.dirty = true;
            return true;
        }
        false
    }
}
