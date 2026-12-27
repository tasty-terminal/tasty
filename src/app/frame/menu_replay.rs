//! GTK 메뉴를 닫은 우클릭을 실제 입력과 같은 창 입구로 다시 보낸다(`MainView::menu_reopen`).

use winit::application::ApplicationHandler;
use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::window::WindowId;

use crate::app::App;
use crate::view::main::menus::menu_reopen::{MenuReopen, ReplayStep};

fn right_button(state: ElementState) -> WindowEvent {
    WindowEvent::MouseInput {
        device_id: DeviceId::dummy(),
        state,
        button: MouseButton::Right,
    }
}

impl App {
    /// 회수한 메뉴를 닫은 우클릭을 재생한다. 버튼이 아직 눌려 있으면 누름만 보내고 실제 뗌을 기다린다. GTK 메뉴는
    /// 버튼을 누른 채 열면 표시되지 않을 수 있다.
    pub(crate) fn replay_menu_reopens(&mut self, event_loop: &ActiveEventLoop) {
        let reopens: Vec<_> = self
            .view
            .views
            .iter_mut()
            .filter_map(|(id, view)| Some((*id, view.as_main_mut()?.menu_reopen.take()?)))
            .collect();
        for (id, reopen) in reopens {
            let moved = WindowEvent::CursorMoved {
                device_id: DeviceId::dummy(),
                position: reopen.at,
            };
            self.window_event(event_loop, id, moved);
            self.window_event(event_loop, id, right_button(ElementState::Pressed));
            if reopen.held {
                self.with_menu_reopen(id, MenuReopen::await_release);
            } else {
                self.window_event(event_loop, id, right_button(ElementState::Released));
                self.with_menu_reopen(id, MenuReopen::released);
            }
        }
    }

    /// 재생한 우클릭 뒤에 온 실제 사건을 본다. 버릴 사건이면 참이다.
    pub(crate) fn settle_menu_replay(
        &mut self,
        event_loop: &ActiveEventLoop,
        id: WindowId,
        event: &WindowEvent,
    ) -> bool {
        match self.with_menu_reopen(id, |reopen| reopen.step(event)) {
            None | Some(ReplayStep::Pass) => false,
            Some(ReplayStep::Drop) => true,
            Some(ReplayStep::ReleaseFirst) => {
                self.window_event(event_loop, id, right_button(ElementState::Released));
                if matches!(event, WindowEvent::CursorLeft { .. }) {
                    self.with_menu_reopen(id, MenuReopen::released);
                }
                false
            }
        }
    }

    fn with_menu_reopen<R>(
        &mut self,
        id: WindowId,
        body: impl FnOnce(&mut MenuReopen) -> R,
    ) -> Option<R> {
        let main = self.view.views.get_mut(&id)?.as_main_mut()?;
        Some(body(&mut main.menu_reopen))
    }
}
