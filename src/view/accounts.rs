//! 계정 창. 플러그인이 등록한 계정 페이지를 왼쪽 목록에 모으고, 고른 페이지의 플러그인 본문을 창 안에 그린다.
//! 창은 매니저를 보지 않는다. 고르기·다시 시도·본문 context 는 쌓아 두고, App 이 틱마다 꺼내 인스턴스를 열고 닫고
//! 새 프레임을 넣는다(`App::sync_accounts_window`).

pub(crate) mod ui;

use std::sync::Arc;

use tasty_plugin_protocol::PopupSetContextParams;
use winit::event::{ElementState, WindowEvent};

use crate::adapters::ui::popup::PopupManager;
use crate::adapters::ui::{LayoutContext, ToastManager};
use crate::gpu::GpuState;
use crate::platform::window_chrome::os_close::{OsCloseButton, OsCloseProbe};
use crate::plugin_bridge::popup_render::page::MeshPage;
use crate::view::ui::{View, sealed};
use crate::view::{ModalView, ViewAction, ViewBase, ViewCtx};
use ui::{AccountPageKey, AccountPageRow, AccountsState, draw_accounts_panel};

/// 창이 그리는 동안 정한 것. App 이 꺼내 처리한다.
#[derive(Default)]
pub(crate) struct AccountsRequests {
    /// 선택이 바뀌어 닫을 본문.
    pub(crate) closed: Vec<MeshPage>,
    /// 본문에 보낼 context. (플러그인 id, 값).
    pub(crate) contexts: Vec<(String, PopupSetContextParams)>,
}

/// 패스 상태. 이 창의 포커스 기록을 가진 팝업 관리자와 목록·본문이다.
struct AccountsUi {
    popups: PopupManager,
    state: AccountsState,
}

impl crate::view::window_input::WindowPopups for AccountsUi {
    fn window_popups(&mut self) -> &mut PopupManager {
        &mut self.popups
    }
}

pub(crate) struct AccountsView {
    pub(crate) base: ViewBase,
    ui: AccountsUi,
    requests: AccountsRequests,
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

/// 저널이 멈추면 창을 다시 그리지 않으므로 직전에 그린 닫기 버튼 상자로 누름을 가린다.
#[derive(Default)]
pub(super) struct HaltedClose {
    pub(super) button: Option<tasty_model::PhysicalRect>,
    cursor: Option<(tasty_model::PhysicalPx, tasty_model::PhysicalPx)>,
    pressed: bool,
}

impl HaltedClose {
    /// 버튼 안에서 왼쪽 버튼을 눌렀다가 그 안에서 떼면 참이다.
    pub(super) fn click(&mut self, event: &WindowEvent) -> bool {
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = Some((
                    tasty_model::PhysicalPx(position.x as f32),
                    tasty_model::PhysicalPx(position.y as f32),
                ));
            }
            WindowEvent::CursorLeft { .. } => {
                self.cursor = None;
                self.pressed = false;
            }
            // 보이는 버튼과 저장한 상자가 어긋난다.
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                self.button = None;
                self.pressed = false;
            }
            WindowEvent::MouseInput {
                state,
                button: winit::event::MouseButton::Left,
                ..
            } => {
                let over = self
                    .button
                    .zip(self.cursor)
                    .is_some_and(|(button, (x, y))| button.contains(x, y));
                match state {
                    ElementState::Pressed => self.pressed = over,
                    ElementState::Released => return std::mem::take(&mut self.pressed) && over,
                }
            }
            _ => {}
        }
        false
    }
}

impl AccountsView {
    pub(crate) fn new(
        gpu: GpuState,
        winit: Arc<winit::window::Window>,
        clipboard: crate::clipboard::terminal::TerminalClipboard,
        rows: Vec<AccountPageRow>,
        last: Option<&AccountPageKey>,
    ) -> Self {
        let mut view = Self {
            base: ViewBase::new(gpu, winit),
            ui: AccountsUi {
                popups: PopupManager::new(),
                state: AccountsState::new(rows, last),
            },
            requests: AccountsRequests::default(),
            shown: false,
            should_close: false,
            toasts: ToastManager::new(),
            clipboard,
            os_close: OsCloseProbe::default(),
            has_os_close: false,
            halted: HaltedClose::default(),
        };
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

    pub(crate) fn state(&self) -> &AccountsState {
        &self.ui.state
    }

    pub(crate) fn state_mut(&mut self) -> &mut AccountsState {
        &mut self.ui.state
    }

    /// 목록을 바꾼다. 달라졌을 때만 다시 그린다.
    pub(crate) fn set_rows(&mut self, rows: Vec<AccountPageRow>) {
        let change = self.ui.state.set_rows(rows);
        self.requests.closed.extend(change.closed);
        if change.changed {
            self.mark_dirty();
        }
    }

    /// 목록의 줄을 누른 것과 같다.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn pick_for_test(&mut self, index: usize) {
        self.requests.closed.extend(self.ui.state.pick(index));
    }

    pub(crate) fn take_requests(&mut self) -> AccountsRequests {
        std::mem::take(&mut self.requests)
    }

    /// 닫히는 창의 본문. 창과 함께 닫을 인스턴스다.
    pub(crate) fn take_pages(&mut self) -> Vec<MeshPage> {
        let mut pages = std::mem::take(&mut self.requests.closed);
        pages.extend(self.ui.state.take_page());
        pages
    }

    /// 페이지의 입력칸이 복사·잘라낸 글을 클립보드에 쓴다.
    pub(crate) fn copy_page_text(&mut self, text: &str) {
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

    /// 편집 키 판정과 egui 를 지난 사건의 창 자체 처리. Esc 는 어느 자리에 포커스가 있든 창을 닫는다.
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
            WindowEvent::KeyboardInput { ref event, .. }
                if event.state == ElementState::Pressed
                    && event.logical_key
                        == winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape) =>
            {
                return self.on_escape();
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

impl View for AccountsView {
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

        // 새 프레임은 egui 패스 전에 디코드한다. 텍스처 이어받기가 끊겼으면 이번 context 에 전체를 요청한다.
        if let Some(page) = self.ui.state.page_mut() {
            self.base.gpu.prepare_mesh_popups(page.frames());
            if self
                .base
                .gpu
                .take_egui_mesh_popup_full_requests()
                .contains(&page.instance())
            {
                page.request_full_textures();
            }
        }

        let os_close = self.has_os_close;
        let toasts = &mut self.toasts;
        let mut picked = None;
        let mut retry = false;
        let mut close = false;
        let mut contexts = Vec::new();
        let mut ime = None;
        let mut region = None;
        let mut close_rect = None;
        let mut full_output =
            self.base
                .gpu
                .run_window_pass(&self.base.winit, &mut self.ui, |ctx, pass| {
                    let out = draw_accounts_panel(ctx, &mut pass.state.state, os_close);
                    picked = picked.or(out.picked);
                    retry |= out.retry;
                    close |= out.close;
                    contexts.extend(out.context);
                    ime = out.ime;
                    region = out.region;
                    close_rect = out.close_rect.map(|rect| {
                        crate::plugin_bridge::mesh_region_of(rect, ctx.pixels_per_point())
                    });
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
        self.halted.button = close_rect;
        if ime.is_some() {
            full_output.platform_output.ime = ime;
        }
        if let Some(page) = self.ui.state.page() {
            let plugin = page.plugin().to_string();
            self.requests
                .contexts
                .extend(contexts.into_iter().map(|params| (plugin.clone(), params)));
        }
        self.base.gpu.retain_drawn_mesh_popups(region.as_slice());

        self.base.finish_egui_frame(full_output);
        if crate::clipboard::copy::copy_egui_text(
            &mut self.base.gpu,
            &mut self.clipboard,
            &mut self.toasts,
        ) {
            self.mark_dirty();
        }

        if let Some(index) = picked {
            self.requests.closed.extend(self.ui.state.pick(index));
            self.mark_dirty();
        }
        if retry {
            self.ui.state.slot = ui::PageSlot::Unopened;
            self.mark_dirty();
        }
        if close {
            // 닫기는 창 사건의 결과로만 나간다. 이 그리기를 부른 사건이 곧바로 돌려준다.
            self.should_close = true;
        }

        self.reveal_after_first_render();
        if self.base.state.dirty {
            self.base.winit.request_redraw();
        }
    }
}

impl ModalView for AccountsView {
    fn shown(&self) -> bool {
        self.shown
    }
    fn set_shown(&mut self, v: bool) {
        self.shown = v;
    }
}

impl sealed::Sealed for AccountsView {}

#[cfg(test)]
#[path = "accounts/tests/window_tests.rs"]
mod tests;
