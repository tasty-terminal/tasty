//! 창이 낸 요청(원격 파일 작업·원격 조회·포트 스캔)의 결과를 받을 창 상태를 찾는다. 마지막 메인 창을 닫거나 macOS에서
//! 최소화하면 창은 사라지고 창 상태만 보관된다. 그동안 온 결과는 보관한 상태가 받고, 다시 연 창이 남은 요청을 이어받는다.
use std::sync::Weak;

use winit::window::WindowId;

use crate::runtime::engine::engine_session::EngineId;
use crate::state::MainViewState;

impl super::super::App {
    /// `view`로 요청을 낸 창 상태와, 그 상태를 가진 창. 보관된 상태면 창이 없다.
    pub(in super::super) fn view_state_mut(
        &mut self,
        view: &Weak<()>,
    ) -> Option<(&mut MainViewState, Option<WindowId>)> {
        if is_unset(view) {
            return None;
        }
        self.view
            .views
            .iter_mut()
            .filter_map(|(id, w)| Some((&mut w.as_main_mut()?.state, Some(*id))))
            .chain(self.engines.parked_popup_views_mut().map(|s| (s, None)))
            .find(|(state, _)| state.webview_identity.ptr_eq(view))
    }

    /// `view`로 요청을 낸 창 상태가 보는 engine.
    pub(in super::super) fn view_state_engine(&self, view: &Weak<()>) -> Option<EngineId> {
        if is_unset(view) {
            return None;
        }
        self.view
            .views
            .iter()
            .find(|(_, w)| {
                w.as_main()
                    .is_some_and(|main| main.state.webview_identity.ptr_eq(view))
            })
            .and_then(|(id, _)| self.engines.of_window(*id))
            .or_else(|| {
                self.engines
                    .parked_sessions()
                    .find(|(_, state, _)| state.webview_identity.ptr_eq(view))
                    .map(|(id, _, _)| id)
            })
    }

    pub(in super::super) fn mark_view_dirty(&mut self, window: Option<WindowId>) {
        if let Some(view) = window.and_then(|id| self.view.views.get_mut(&id)) {
            view.mark_dirty();
        }
    }

    /// 보관했던 창 상태를 가진 새 창 `window`가 없앤 창 `parked`의 요청을 이어받는다.
    pub(in super::super) fn resume_view_requests(&mut self, parked: &Weak<()>, window: WindowId) {
        if is_unset(parked) {
            return;
        }
        let Some(view) = self
            .view
            .views
            .get(&window)
            .and_then(|w| w.as_main())
            .map(|main| main.state.webview_identity.clone())
        else {
            return;
        };
        self.move_remote_files(parked, &view);
        self.move_port_scans(parked, &view);
        self.move_remote_browsers(parked, &view);
    }
}

/// 창을 연 적이 없는 상태의 표지인지. 그런 값끼리는 서로 같으므로 요청의 주인으로 쓰지 않는다.
fn is_unset(view: &Weak<()>) -> bool {
    view.ptr_eq(&Weak::new())
}

// X11 이벤트 루프로 App을 만드는 시험이라 Linux에서만 컴파일한다.
#[cfg(all(test, target_os = "linux"))]
#[path = "tests/view_requests_tests.rs"]
mod tests;
