//! 네이티브 메뉴를 여는 순서. redraw는 engine을 빌린 채 항목을 정해 맡기고(`open_native_menu`), App이
//! domain을 세션 스레드에 넘긴 뒤 연다(`show_queued_menu`). Windows·macOS의 메뉴 호출은 사용자가 닫을 때까지
//! 돌아오지 않으므로 그동안의 IPC 요청과 터미널 출력은 세션 스레드가 처리한다. 고른 항목은 domain을 되찾은 뒤
//! 그때의 engine으로 처리한다.

use super::super::{MainView, MenuContinuation};
use crate::platform::native_menu::{
    MenuItem, MenuOutcome, show_context_menu, warn_if_menu_anchor_scale_premise_broken,
};
use crate::runtime::engine::engine_read::EngineRead;
use crate::view::ui::View;

/// 여는 것을 App에 맡긴 메뉴.
pub(crate) struct QueuedMenu {
    x: f32,
    y: f32,
    items: Vec<MenuItem>,
    cont: MenuContinuation,
}

/// 여는 호출이 닫힌 결과까지 가지고 돌아온 메뉴.
pub(crate) struct ClosedMenu {
    choice: Option<u32>,
    cont: MenuContinuation,
}

/// 시험이 OS 메뉴 대신 두는 응답. 돌아올 때까지 메뉴가 열려 있는 것으로 본다.
#[cfg(test)]
pub(crate) type MenuStub = Box<dyn FnOnce(&[MenuItem]) -> MenuOutcome>;

impl MainView {
    /// native 메뉴를 열도록 맡긴다. 결과는 메뉴가 닫힌 뒤 `cont`가 받는다. 그 사이 대상이 없어지거나 옮겨졌을 수
    /// 있으므로 `cont`는 받은 engine에서 대상을 다시 찾는다.
    /// `x`/`y`는 논리 좌표다. 플랫폼 백엔드가 그것을 자기 논리 좌표계로 읽는다.
    pub(in super::super) fn open_native_menu(
        &mut self,
        engine: &EngineRead<'_>,
        x: f32,
        y: f32,
        items: &[MenuItem],
        cont: impl FnOnce(&mut MainView, &EngineRead<'_>, Option<u32>) + 'static,
    ) {
        #[cfg(debug_assertions)]
        super::debug_menu::answer_or_return!(self, engine, items, cont);
        // engine은 debug 응답만 읽는다. release에서는 쓰는 곳이 없다.
        #[cfg(not(debug_assertions))]
        let _ = engine;
        self.queued_menu = Some(QueuedMenu {
            x,
            y,
            items: items.to_vec(),
            cont: Box::new(cont),
        });
    }

    /// 맡은 메뉴를 연다. engine을 빌리지 않는다. Windows·macOS에서는 메뉴가 닫힐 때까지 돌아오지 않고 닫힌
    /// 메뉴를 돌려준다. Linux의 메뉴는 열린 채 남고 결과를 `poll_pending_native_menu`가 회수한다.
    pub(crate) fn show_queued_menu(&mut self) -> Option<ClosedMenu> {
        let QueuedMenu { x, y, items, cont } = self.queued_menu.take()?;
        match self.show_native_menu(x, y, &items) {
            #[cfg(target_os = "linux")]
            MenuOutcome::Unavailable => {
                self.show_fallback_menu(x, y, &items, cont);
                None
            }
            MenuOutcome::Ready(choice) => Some(ClosedMenu { choice, cont }),
            MenuOutcome::Pending(handle) => {
                // 두 좌표계의 배율이 같아야 앵커가 맞는다. Linux/GTK에서만 출처가 갈린다(winit과 GDK).
                warn_if_menu_anchor_scale_premise_broken(self.base.winit.scale_factor());
                self.pending_menu = Some((handle, cont));
                // 메뉴를 연 프레임만 그린다. 이후 폴링은 about_to_wait가 진행한다.
                self.mark_dirty();
                None
            }
        }
    }

    fn show_native_menu(&mut self, x: f32, y: f32, items: &[MenuItem]) -> MenuOutcome {
        #[cfg(test)]
        if let Some(stub) = self.menu_stub.take() {
            return stub(items);
        }
        // TrackPopupMenu는 중첩 메시지 루프를 돈다.
        #[cfg(windows)]
        crate::host_api::webview::entering_nested_message_loop();
        show_context_menu(self.base.winit.as_ref(), x as f64, y as f64, items)
    }

    #[cfg(target_os = "linux")]
    fn show_fallback_menu(&mut self, x: f32, y: f32, items: &[MenuItem], cont: MenuContinuation) {
        use crate::adapters::ui::menus::fallback_menu::{ID, Menu};
        let (menu, pos) = Menu::new(&self.base.gpu.egui_ctx, items, egui::pos2(x, y));
        self.state.dialogs.fallback_menu = Some(menu);
        let req = crate::intent::OpenRequest::new(ID, tasty_model::popup_kind::PopupScope::Window)
            .at(pos)
            .focused();
        self.fallback_cont = Some(cont);
        self.state.dispatch_intent(
            crate::intent::UiIntent::OpenPopup(req).from_user_menu("fallback_menu"),
        );
        self.mark_dirty();
    }

    /// 닫힌 메뉴의 결과를 지금의 engine으로 처리한다.
    pub(crate) fn finish_closed_menu(&mut self, engine: &EngineRead<'_>, closed: ClosedMenu) {
        (closed.cont)(self, engine, closed.choice);
        self.mark_dirty();
    }
}
