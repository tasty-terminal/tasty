//! 플러그인 관리 모달. 읽기 전용 스냅샷을 표시하고 사용자 조작은 큐에 넣는다.
//! App이 조작을 PluginManager에 반영한 뒤 스냅샷을 갱신한다.

pub mod ui;

use std::sync::Arc;

use winit::event::WindowEvent;

use crate::adapters::ui::{LayoutContext, ToastManager};
use crate::gpu::GpuState;
use crate::platform::window_chrome::os_close::{OsCloseButton, OsCloseProbe};
use crate::plugins_ui::{self, PluginsAction, PluginsSnapshot, PluginsUiState};
use crate::view::ui::{View, sealed};
use crate::view::{ModalView, ViewAction, ViewBase, ViewCtx};

pub struct PluginsView {
    pub base: ViewBase,
    pub snapshot: PluginsSnapshot,
    pub pending_actions: Vec<PluginsAction>,
    ui_state: PluginsUiState,
    shown: bool,
    should_close: bool,
    pub(crate) toasts: ToastManager,
    /// This window's clipboard: egui widget copies go through the copy door with it.
    clipboard: crate::clipboard::terminal::TerminalClipboard,
    /// OS 제목 줄의 닫기 버튼을 잰다. 결과는 `ui_state.os_close`에 둔다.
    os_close: OsCloseProbe,
}

impl PluginsView {
    pub fn new(
        gpu: GpuState,
        winit: Arc<winit::window::Window>,
        clipboard: crate::clipboard::terminal::TerminalClipboard,
        snapshot: PluginsSnapshot,
    ) -> Self {
        let mut view = Self {
            base: ViewBase::new(gpu, winit),
            clipboard,
            snapshot,
            pending_actions: Vec::new(),
            ui_state: PluginsUiState::default(),
            shown: false,
            should_close: false,
            toasts: ToastManager::new(),
            os_close: OsCloseProbe::default(),
        };
        view.follow_os_close();
        view
    }

    /// OS 닫기 버튼 유무를 다시 재고, 달라졌으면 헤더를 다시 그리게 한다. 창이 나타나기 전이라 아직 모르면
    /// X를 두지 않는다. 그래야 제목 줄이 있는 창의 첫 프레임에 X가 보였다 사라지지 않는다.
    fn follow_os_close(&mut self) {
        let has = self.os_close.read(&self.base.winit) != OsCloseButton::Absent;
        if self.ui_state.os_close != has {
            self.ui_state.os_close = has;
            self.mark_dirty();
        }
    }

    /// 메인 루프가 actions를 적용한 뒤 호출하여 화면을 새 데이터로 갱신.
    pub fn refresh_snapshot(&mut self, snapshot: PluginsSnapshot) {
        self.snapshot = snapshot;
        self.mark_dirty();
    }

    /// App이 Add 탭의 추가 요청을 처리했다. 성공하면 입력 화면으로 돌아가고, 실패하면 확인한
    /// 판정과 버튼을 그대로 둔다. 실패 원인은 함께 띄우는 토스트가 알린다.
    pub fn finish_add(&mut self, installed: bool) {
        self.ui_state.finish_add(installed);
        self.mark_dirty();
    }

    /// App이 Tasty Hub의 설치·업데이트·제거를 끝냈다. 실패하면 원문을 받는다.
    pub fn finish_hub_job(&mut self, error: Option<String>) {
        use crate::adapters::ui::ToastKind;
        if let Some((message, done)) = self.ui_state.hub.finish_job(error) {
            let kind = if done {
                ToastKind::Success
            } else {
                ToastKind::Error
            };
            self.push_toast(message, kind);
        }
        self.mark_dirty();
    }

    /// App이 예약 id 폴더 제거를 끝냈다. 바를 평소로 되돌린다. 행은 스냅샷이 정한다.
    pub fn finish_remove_reserved(&mut self) {
        self.ui_state.finish_remove_reserved();
        self.mark_dirty();
    }

    /// 모달 윈도우 영역에 toast를 띄운다. `Add` 탭에서 설치 성공/실패 알림 등에 사용.
    pub fn push_toast(&mut self, message: impl Into<String>, kind: crate::adapters::ui::ToastKind) {
        self.toasts
            .push(message, kind, crate::adapters::ui::ToastScope::Window);
        self.mark_dirty();
    }
}

impl View for PluginsView {
    fn window_input(
        &mut self,
    ) -> Option<(
        &mut crate::gpu::GpuState,
        &mut crate::adapters::ui::popup::PopupManager,
    )> {
        use crate::view::window_input::WindowPopups;
        Some((&mut self.base.gpu, self.ui_state.window_popups()))
    }

    fn poll_directory_reads(&mut self, reader: &mut dyn crate::ports::directory::DirectoryReader) {
        if self.ui_state.folder_chooser.poll(reader) {
            self.mark_dirty();
        }
    }

    fn base(&self) -> &ViewBase {
        &self.base
    }
    fn base_mut(&mut self) -> &mut ViewBase {
        &mut self.base
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn handle_event(&mut self, event: WindowEvent, _ctx: &mut ViewCtx<'_>) -> ViewAction {
        if matches!(event, WindowEvent::RedrawRequested)
            && let Some(action) = crate::view::replay_edit_keys(self, Self::handle_judged_event)
        {
            return action;
        }
        self.handle_judged_event(event, None)
    }

    fn render(&mut self) {
        // 표면이 다음 시도를 기다리면 이른 redraw는 그리지 않고 dirty를 남긴다(그 시각에 깨운다).
        if !self.base.state.dirty || !self.base.ready_to_draw() {
            return;
        }
        self.base.begin_frame();

        let snapshot = &self.snapshot;
        let actions = &mut self.pending_actions;
        let toasts = &mut self.toasts;

        let window = &self.base.winit;
        let ui_state = &mut self.ui_state;
        let full_output = self
            .base
            .gpu
            .run_window_pass(window, ui_state, |ctx, pass| {
                plugins_ui::draw_plugins_panel(ctx, snapshot, pass.state, actions);

                let empty_layout = LayoutContext {
                    active_workspace: 0,
                    active_workspace_id: 0,
                    pane_rects: Vec::new(),
                    surface_rects: Vec::new(),
                    active_tab_ids: Vec::new(),
                    workspace_rect: None,
                    surface_owners: Vec::new(),
                    tab_content_rects: Vec::new(),
                };
                toasts.draw(ctx, &empty_layout, false);
            });

        self.base.finish_egui_frame(full_output);
        if crate::clipboard::copy::copy_egui_text(
            &mut self.base.gpu,
            &mut self.clipboard,
            &mut self.toasts,
        ) {
            self.mark_dirty();
        }

        self.reveal_after_first_render();

        if !self.pending_actions.is_empty() {
            // actions를 메인 루프에서 처리하도록 윈도우를 다시 깨움.
            self.base.winit.request_redraw();
        }

        if self.base.state.dirty {
            self.base.winit.request_redraw();
        }
    }
}

impl ModalView for PluginsView {
    fn shown(&self) -> bool {
        self.shown
    }
    fn set_shown(&mut self, v: bool) {
        self.shown = v;
    }
}

impl sealed::Sealed for PluginsView {}

impl PluginsView {
    /// 창 이벤트 하나. 편집 키 판정이 가져간 이벤트는 egui와 창 자체 처리 모두 건너뛰고, 보류가 풀리면
    /// `replay_edit_keys`로 다시 온다. `judged`는 그때 원래 키가 판정받은 편집이다.
    fn handle_judged_event(
        &mut self,
        event: WindowEvent,
        judged: Option<crate::adapters::ui::input::edit_key::EditKey>,
    ) -> ViewAction {
        // RedrawRequested 를 egui 에 넘기면 항상 repaint=true → mark_dirty →
        // request_redraw → RedrawRequested 무한 루프(busy-loop)가 된다. 렌더는
        // 아래 RedrawRequested arm 이 담당하므로 egui input 으로 넘기지 않는다.
        let to_egui = !matches!(&event, WindowEvent::RedrawRequested);
        crate::view::judged_window_event(
            self,
            event,
            judged,
            to_egui,
            crate::view::judged_event::WindowOwn::plain(Self::own_event),
            Self::window_input,
        )
    }

    /// 편집 키 판정과 egui를 지난 이벤트의 창 자체 처리.
    fn own_event(&mut self, event: WindowEvent) -> ViewAction {
        // 장식만 바뀌면 다시 그리기나 이동 사건만 온다. 같은 값이면 다시 그리지 않는다.
        if matches!(
            event,
            WindowEvent::RedrawRequested | WindowEvent::Moved(_) | WindowEvent::Resized(_)
        ) {
            self.follow_os_close();
        }
        match event {
            WindowEvent::CloseRequested => {
                self.should_close = true;
                return ViewAction::Close;
            }
            WindowEvent::Resized(new_size) => {
                self.base.gpu.resize(new_size);
                self.mark_dirty();
            }
            WindowEvent::RedrawRequested => {
                self.render();
            }
            WindowEvent::CursorMoved { .. } => {
                self.mark_dirty();
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.base.state.modifiers = modifiers.state();
            }
            _ => {}
        }

        if self.should_close {
            ViewAction::Close
        } else {
            ViewAction::None
        }
    }
}
