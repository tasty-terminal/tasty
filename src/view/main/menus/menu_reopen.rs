//! GTK 메뉴가 열린 채 창의 다른 곳을 우클릭한 누름의 재생. 메뉴가 포인터를 잡고 있어 그 누름은 winit에 오지 않는다.
//! 메뉴의 닫힘을 회수한 뒤 App이 같은 자리의 우클릭을 창 입구로 다시 보낸다(`app/frame/menu_replay.rs`).

use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};

use super::super::MainView;
use crate::platform::native_menu::OutsideSecondaryPress;

/// 다시 보낼 우클릭.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Reopen {
    /// 창 안의 물리 좌표.
    pub(crate) at: PhysicalPosition<f64>,
    /// 버튼이 아직 눌려 있어 뗌은 winit이 보낸다.
    pub(crate) held: bool,
}

/// 재생한 누름의 실제 뗌을 어떻게 볼지.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum RealRelease {
    #[default]
    None,
    /// 누름만 재생했다. 실제 뗌이 클릭을 끝낸다.
    Awaited,
    /// 뗌까지 재생했다. 짝 없는 실제 뗌이 뒤늦게 오면 버린다.
    Stray,
}

/// 재생 뒤에 온 실제 사건을 처리하는 방법.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReplayStep {
    Pass,
    Drop,
    /// 이 사건 앞에 뗌을 먼저 보낸다.
    ReleaseFirst,
}

#[derive(Default)]
pub(crate) struct MenuReopen {
    queued: Option<Reopen>,
    real_release: RealRelease,
}

impl MenuReopen {
    pub(crate) fn take(&mut self) -> Option<Reopen> {
        self.queued.take()
    }

    /// 누름만 재생했다.
    pub(crate) fn await_release(&mut self) {
        self.real_release = RealRelease::Awaited;
    }

    /// 뗌까지 재생했다.
    pub(crate) fn released(&mut self) {
        self.real_release = RealRelease::Stray;
    }

    /// 창에 온 사건 하나를 본다. 버튼을 누른 채 창을 나가면 뗌이 이 창에 오지 않을 수 있어 나가기 전에 클릭을 끝낸다.
    pub(crate) fn step(&mut self, event: &WindowEvent) -> ReplayStep {
        let state = self.real_release;
        match event {
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } => {
                self.real_release = RealRelease::None;
                if state == RealRelease::Awaited {
                    ReplayStep::ReleaseFirst
                } else {
                    ReplayStep::Pass
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Right,
                ..
            } => {
                self.real_release = RealRelease::None;
                if state == RealRelease::Stray {
                    ReplayStep::Drop
                } else {
                    ReplayStep::Pass
                }
            }
            WindowEvent::CursorLeft { .. } if state == RealRelease::Awaited => {
                self.real_release = RealRelease::None;
                ReplayStep::ReleaseFirst
            }
            _ => ReplayStep::Pass,
        }
    }
}

/// 화면의 물리 좌표를 창 안의 물리 좌표로 바꾼다. 창 밖이면 없다.
fn in_window(
    (x, y): (f64, f64),
    origin: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
) -> Option<PhysicalPosition<f64>> {
    let (x, y) = (x - f64::from(origin.x), y - f64::from(origin.y));
    let inside = x >= 0.0 && y >= 0.0 && x < f64::from(size.width) && y < f64::from(size.height);
    inside.then_some(PhysicalPosition::new(x, y))
}

impl MainView {
    /// 메뉴를 닫은 우클릭을 재생하도록 둔다.
    pub(in super::super) fn queue_menu_reopen(&mut self, press: Option<OutsideSecondaryPress>) {
        let Some(press) = press else { return };
        let window = &self.base.winit;
        let origin = match window.inner_position() {
            Ok(origin) => origin,
            Err(e) => {
                tracing::warn!("menu reopen: window position unavailable: {e}");
                return;
            }
        };
        self.menu_reopen.queued =
            in_window((press.x, press.y), origin, window.inner_size()).map(|at| Reopen {
                at,
                held: press.held,
            });
    }
}

#[cfg(test)]
#[path = "tests/menu_reopen_tests.rs"]
mod tests;
