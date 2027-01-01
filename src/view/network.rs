//! 네트워크 창. 입력은 다음 틱에 넘기고 그릴 때는 게시된 값만 읽는다.

pub(crate) mod data;
mod ui;

use std::sync::Arc;
use std::time::Instant;

use tasty_ui_widgets::network::{ConfigureRequest, NetworkWindowState};
use winit::event::WindowEvent;

use crate::adapters::ui::popup::PopupManager;
use crate::adapters::ui::{LayoutContext, ToastManager};
use crate::gpu::GpuState;
use crate::platform::window_chrome::os_close::{OsCloseButton, OsCloseProbe};
use crate::view::accounts::HaltedClose;
use crate::view::ui::{View, sealed};
use crate::view::{ViewAction, ViewBase, ViewCtx};
use data::Snapshot;

struct NetworkUi {
    popups: PopupManager,
    state: NetworkWindowState,
}

impl crate::view::window_input::WindowPopups for NetworkUi {
    fn window_popups(&mut self) -> &mut PopupManager {
        &mut self.popups
    }
}

pub(crate) struct NetworkView {
    pub(crate) base: ViewBase,
    ui: NetworkUi,
    pub(crate) configure: Option<ConfigureRequest>,
    pub(crate) retry_read: bool,
    pub(crate) snapshot: Snapshot,
    pub(crate) next_read: Instant,
    pub(crate) next_budget: Instant,
    pub(crate) refused: Option<String>,
    shown: bool,
    should_close: bool,
    pub(crate) toasts: ToastManager,
    clipboard: crate::clipboard::terminal::TerminalClipboard,
    /// OS 제목 줄의 닫기 버튼을 잰다. 결과는 `has_os_close`에 둔다.
    os_close: OsCloseProbe,
    has_os_close: bool,
    /// 직전에 그린 머리의 닫기 버튼 상자(물리 px)와, 저널이 멈춘 동안의 포인터·누름.
    halted: HaltedClose,
}

impl NetworkView {
    pub(crate) fn new(
        gpu: GpuState,
        winit: Arc<winit::window::Window>,
        clipboard: crate::clipboard::terminal::TerminalClipboard,
        now: Instant,
    ) -> Self {
        let mut view = Self {
            base: ViewBase::new(gpu, winit),
            ui: NetworkUi {
                popups: PopupManager::new(),
                state: NetworkWindowState::default(),
            },
            configure: None,
            retry_read: false,
            snapshot: Snapshot::empty(tasty_settings::NetworkRole::Leaf),
            next_read: now,
            next_budget: now,
            refused: None,
            shown: false,
            should_close: false,
            toasts: ToastManager::new(),
            clipboard,
            os_close: OsCloseProbe::default(),
            has_os_close: false,
            halted: HaltedClose::default(),
        };
        view.ui.state.focus_header = true;
        view.follow_os_close();
        view
    }

    /// OS 닫기 버튼 유무를 다시 잰다. 아직 모르면 머리에 두지 않는다(플러그인 창과 같은 규칙).
    fn follow_os_close(&mut self) {
        let has = self.os_close.read(&self.base.winit) != OsCloseButton::Absent;
        if self.has_os_close != has {
            self.has_os_close = has;
            self.mark_dirty();
        }
    }

    fn copy_id(&mut self, text: &str) {
        crate::clipboard::copy::copy_text(
            &mut self.clipboard,
            &mut self.toasts,
            text,
            false,
            crate::clipboard::copy::CopyToast::Copied,
            Vec::new(),
            crate::adapters::ui::ToastScope::Window,
        );
        self.mark_dirty();
    }

    /// 저널이 멈춘 동안의 창 사건. 머리의 닫기 버튼을 눌렀으면 참이고 호출자가 창을 닫는다.
    pub(crate) fn halted_close_click(&mut self, event: &WindowEvent) -> bool {
        self.halted.click(event)
    }

    fn handle_judged_event(
        &mut self,
        event: WindowEvent,
        judged: Option<crate::adapters::ui::input::edit_key::EditKey>,
    ) -> ViewAction {
        // RedrawRequested 를 egui 에 넘기면 항상 다시 그리기를 요청해 끝없이 돈다.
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

    /// 편집 키 판정과 egui 를 지난 사건의 창 자체 처리.
    fn own_event(&mut self, event: WindowEvent) -> ViewAction {
        if matches!(
            event,
            WindowEvent::RedrawRequested | WindowEvent::Moved(_) | WindowEvent::Resized(_)
        ) {
            self.follow_os_close();
        }
        match event {
            WindowEvent::CloseRequested => return ViewAction::Close,
            WindowEvent::Resized(new_size) => {
                self.base.gpu.resize(new_size);
                self.mark_dirty();
            }
            WindowEvent::RedrawRequested => self.render(),
            WindowEvent::CursorMoved { .. } => self.mark_dirty(),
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

impl View for NetworkView {
    fn window_input(&mut self) -> Option<(&mut GpuState, &mut PopupManager)> {
        Some((&mut self.base.gpu, &mut self.ui.popups))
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
        if !self.base.state.dirty || !self.base.ready_to_draw() {
            return;
        }
        self.base.begin_frame();

        let mut copy = None;
        let mut close = false;
        let snapshot = &self.snapshot;
        let os_close = self.has_os_close;
        let output = self
            .base
            .gpu
            .run_window_pass(&self.base.winit, &mut self.ui, |ctx, pass| {
                let out = ui::draw(ctx, &mut pass.state.state, snapshot, os_close);
                self.configure = self.configure.take().or(out.configure);
                self.retry_read |= out.retry_read;
                copy = copy.take().or(out.copy_id);
                close |= out.close;
                self.halted.button = out
                    .close_rect
                    .map(|rect| crate::plugin_bridge::mesh_region_of(rect, ctx.pixels_per_point()));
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

                self.toasts.draw(ctx, &empty_layout, false);
            });
        self.base.finish_egui_frame(output);
        if crate::clipboard::copy::copy_egui_text(
            &mut self.base.gpu,
            &mut self.clipboard,
            &mut self.toasts,
        ) {
            self.mark_dirty();
        }

        if let Some(id) = copy {
            self.copy_id(&id)
        }
        self.should_close |= close;
        if !self.shown {
            self.base.winit.set_visible(true);
            self.shown = true;
        }
        if self.base.state.dirty {
            self.base.winit.request_redraw();
        }
    }
}
impl sealed::Sealed for NetworkView {}
