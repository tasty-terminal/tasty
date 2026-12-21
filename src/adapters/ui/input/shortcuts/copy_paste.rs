//! Copy/Paste 단축키.

use crate::runtime::engine::engine_read::EngineRead;

use crate::view::main::MainView;
use crate::view::main::pointer::selection::should_copy_via_focused_selection;
use crate::view::ui::View as _;

/// 단축키와 명령 팔레트가 공유하는 탐색기 파일 액션.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExplorerAction {
    SelectAll,
    CopyPath,
    CopyFiles,
    CutFiles,
    PasteFiles,
    Rename,
    Trash,
}

/// 최소화하거나 원격에서 점유한 본문에는 단축키와 팔레트 입력을 전달하지 않는다.
pub(super) fn body_hidden(engine: &EngineRead<'_>, sid: Option<u32>) -> bool {
    sid.is_some_and(|sid| engine.live.suppresses_body_input(sid))
}

impl MainView {
    /// `sid` 를 대상으로 복사한다. 실제로 복사하지 못하면(선택 없음·추출 글자 빔·쓰기 실패) false 라서 원래 키가
    /// 다음 처리자로 간다. 붙여넣기 직후 쿨다운의 안내만은 예외로 소비한다. 포커스를 다시 읽지 않는다.
    pub(crate) fn run_copy_on(&mut self, engine: &EngineRead<'_>, sid: Option<u32>) -> bool {
        // 붙여넣기 직후 짧은 시간 동안은 오타 방지를 위해 복사·SIGINT 없이 안내만 한다.
        if let Some(t) = self.last_terminal_paste_at
            && t.elapsed() < crate::view::main::PASTE_CTRL_C_COOLDOWN
        {
            let scope = crate::adapters::ui::ToastScope::Surface(sid.unwrap_or(0));
            self.state
                .toasts
                .push_info(crate::i18n::t("toast.ctrl_c_ignored_after_paste"), scope);
            self.mark_dirty();
            return true;
        }
        // 키보드 복사는 대상 surface와 선택 영역의 surface가 같을 때만 한다.
        // 다른 surface의 이전 선택을 복사해 현재 탐색기의 입력을 가로채지 않게 한다.
        let sel_surface_id = self
            .presentation
            .selection
            .mouse
            .as_ref()
            .map(|s| s.surface_id);
        let selection_targets_focus = should_copy_via_focused_selection(sel_surface_id, sid);
        if selection_targets_focus && self.copy_selection_to_clipboard(engine) {
            self.mark_dirty();
            return true;
        }
        if body_hidden(engine, sid) {
            return false;
        }
        let Some(sid) = sid else {
            return false;
        };
        let st = self.state.surface_type_of(engine, sid);
        // 선택 위젯은 플러그인 egui Context에 있으므로 Copy 이벤트를 해당 surface에 보낸다.
        if st.kind_capability(engine, |d| d.egui_copy) && egui_mesh_surface(engine, sid) {
            self.egui_mesh_push_copy(sid);
            self.mark_dirty();
            return true;
        }
        false
    }

    /// copy_path capability가 있는 포커스 대상의 파일 액션을 처리한다.
    /// 파일 작업은 context menu와 같은 함수를 호출해 충돌·잘못된 붙여넣기 처리를 공유한다.
    pub(super) fn handle_explorer_shortcut(
        &mut self,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        commands: super::captured::NodeCommands<'_>,
        edit_judged: bool,
        target: &crate::state::focusing::command_target::CommandTarget,
    ) -> bool {
        for id in [
            "select_all",
            "copy_path",
            "explorer_rename",
            "explorer_trash",
        ] {
            if commands.has(id)
                && super::surface_actions::held_for_draft(&mut self.state, engine, target, id)
            {
                return true;
            }
        }
        let Some(sid) = target.surface_id() else {
            return false;
        };
        if !self
            .state
            .surface_type_of(engine, sid)
            .kind_capability(engine, |d| d.copy_path)
        {
            return false;
        }
        if commands.cancels_address() && self.cancel_explorer_address_check(sid) {
            return true;
        }
        if self
            .state
            .explorer_views
            .get(sid)
            .is_some_and(|v| v.text_input_active())
        {
            return false;
        }
        // 편집 판정을 마친 키는 파일 복사·잘라내기·붙여넣기로 다시 고르지 않는다.
        let edit = |id: &str| !edit_judged && commands.has(id);
        let action = if commands.has("select_all") {
            ExplorerAction::SelectAll
        } else if commands.has("copy_path") {
            ExplorerAction::CopyPath
        } else if edit("copy") {
            ExplorerAction::CopyFiles
        } else if edit("cut") {
            ExplorerAction::CutFiles
        } else if edit("paste") {
            ExplorerAction::PasteFiles
        } else if commands.has("explorer_rename") {
            ExplorerAction::Rename
        } else if commands.has("explorer_trash") {
            ExplorerAction::Trash
        } else {
            return self.handle_explorer_list_key(engine, commands, sid);
        };
        self.run_explorer_action_on(engine, action, Some(sid))
    }

    /// `sid` 의 탐색기에 파일 액션을 실행한다. 팔레트는 키보드 앞단 검사를 거치지 않으므로 여기서도
    /// capability를 확인한다. 포커스를 다시 읽지 않는다. 액션이 실제로 무언가를 했을 때만 true다(선택 없음·원격
    /// 거절·붙여넣을 목록 없음은 false). 파일 작업은 요청 접수를 한 것으로 보고, 그 뒤 실패는 작업 알림이 맡는다.
    pub(crate) fn run_explorer_action_on(
        &mut self,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        action: ExplorerAction,
        sid: Option<u32>,
    ) -> bool {
        if body_hidden(engine, sid) {
            return false;
        }
        let Some(sid) = sid else {
            return false;
        };
        if !self
            .state
            .surface_type_of(engine, sid)
            .kind_capability(engine, |d| d.copy_path)
        {
            return false;
        }
        let Some(panel) = engine
            .find_surface_by_id(sid)
            .and_then(|surface| surface.explorer())
        else {
            return false;
        };
        let cwd = panel.current_root().to_path_buf();
        let sid = panel.id;
        let selected = |view: &MainView| -> Vec<std::path::PathBuf> {
            view.state
                .explorer_views
                .get(sid)
                .map(|v| v.selected.owned().collect())
                .unwrap_or_default()
        };
        let acted = match action {
            ExplorerAction::Rename | ExplorerAction::Trash => {
                self.run_explorer_item_key(engine, sid, action)
            }
            ExplorerAction::SelectAll => match self.state.explorer_views.get_mut(sid) {
                Some(view) => {
                    view.select_all();
                    true
                }
                None => false,
            },
            ExplorerAction::CopyPath => self
                .state
                .explorer_views
                .get(sid)
                .and_then(|v| v.selected_paths_text())
                .is_some_and(|text| {
                    self.copy_text(
                        &text,
                        false,
                        crate::clipboard::copy::CopyToast::CopiedPath,
                        Vec::new(),
                        crate::adapters::ui::ToastScope::Surface(sid),
                    )
                }),
            ExplorerAction::CopyFiles | ExplorerAction::CutFiles => {
                let paths = selected(self);
                !paths.is_empty()
                    && self.explorer_menu_set_clipboard(
                        engine,
                        sid,
                        &paths,
                        action == ExplorerAction::CutFiles,
                    )
            }
            ExplorerAction::PasteFiles => self.explorer_menu_paste(
                engine,
                sid,
                &[],
                &cwd,
                false,
                crate::intent::IntentOrigin::User {
                    source: crate::intent::UserSource::Shortcut("paste"),
                },
            ),
        };
        // 하지 않은 액션도 실패 토스트를 띄웠을 수 있다.
        self.mark_dirty();
        acted
    }

    /// `sid` 에 붙여 넣는다. 포커스를 다시 읽지 않는다. 붙여 넣었거나 읽기를 시작했을 때만 true다. 빈 클립보드·읽기
    /// 실패(토스트는 띄운다)·넣을 터미널 없음은 false라서 원래 키가 다음 처리자로 간다.
    pub(crate) fn run_paste_on(&mut self, engine: &EngineRead<'_>, sid: Option<u32>) -> bool {
        // 최소화한 본문에는 넣지 않는다. 키는 여기서 끝난다.
        if body_hidden(engine, sid) {
            return true;
        }
        let at = std::time::Instant::now();
        let st = sid.map_or(crate::state::FocusedSurfaceType::None, |sid| {
            self.state.surface_type_of(engine, sid)
        });
        // egui_paste는 플러그인이 처리하므로 터미널 입력으로 넘기지 않고, 대상 egui-mesh
        // surface에 Paste 이벤트를 보낸다. 클립보드에서 필요한 형식은 플러그인이 직접 읽는다.
        if st.kind_capability(engine, |d| d.egui_paste) {
            self.record_paste_typing(engine, sid, at);
            if let Some(sid) = sid.filter(|sid| egui_mesh_surface(engine, *sid)) {
                self.egui_mesh_push_paste(sid);
                self.mark_dirty();
            }
            return true;
        }
        // 터미널이 아니면 글자도 이미지도 넣을 곳이 없으므로 클립보드를 읽지 않는다.
        if sid.is_none_or(|sid| engine.terminals.get(sid).is_none()) {
            return false;
        }
        let pasted = self.paste_to_terminal_on(engine, sid);
        // 하지 않은 붙여넣기도 실패 토스트를 띄웠을 수 있다.
        self.mark_dirty();
        if pasted == crate::view::main::pointer::clipboard::TerminalPaste::NotDelivered {
            return false;
        }
        if pasted == crate::view::main::pointer::clipboard::TerminalPaste::Delivered {
            self.record_paste_typing(engine, sid, at);
        }
        true
    }

    /// 키보드와 팔레트 붙여넣기 모두 사용자 입력으로 기록한다. 붙여 넣은 때에만 한 번 부른다.
    pub(crate) fn record_paste_typing(
        &mut self,
        engine: &EngineRead<'_>,
        sid: Option<u32>,
        at: std::time::Instant,
    ) {
        if let Some(sid) = sid
            && let Some(target) =
                crate::runtime::surfaces::surface_binding::SurfaceBinding::capture(engine, sid)
        {
            self.state.dispatch_intent(
                crate::intent::Intent::Engine(
                    crate::app::engine_action::EngineAction::RecordTyping { target, at },
                )
                .from_user_shortcut("paste"),
            );
        }
    }
}

/// `sid` 가 egui-mesh surface 다. 다른 종류에는 편집 이벤트를 보내지 않는다.
fn egui_mesh_surface(engine: &EngineRead<'_>, sid: u32) -> bool {
    engine
        .find_surface_by_id(sid)
        .is_some_and(|surface| surface.mesh().is_some())
}
