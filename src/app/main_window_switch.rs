//! 일반 메인 윈도우 전환의 App 몫: 창 목록 갱신, 포커스 이동, 번호 지정.
//! 디스플레이 윈도우와 플러그인 창은 목록에 넣지 않는다. 대상 판정은 `src/state/main_window_switch.rs`에 있다.

use winit::window::WindowId;

use crate::app::App;
use crate::app::engine_registry::WindowAttachment;
use crate::state::main_window_switch::{Roster, WindowNumber, assignable};
use crate::view::main::role::RoleScope;
use crate::view::ui::View as _;

impl App {
    /// 메인 역할이고 플러그인이 연 창이 아닌가. 플러그인 창은 역할이 메인이라 따로 거른다.
    pub(crate) fn is_ordinary_main_window(&self, window: WindowId) -> bool {
        !self.plugin_windows.contains(window)
            && self
                .view
                .views
                .get(&window)
                .is_some_and(|view| RoleScope::MainOnly.admits(view.window_role()))
    }

    /// 일반 메인 윈도우를 생성 순서로. engine 번호는 발급 순서대로 커지고 보관했다가 복원해도 같다.
    fn ordinary_main_windows(&self) -> Vec<(WindowAttachment, Option<WindowNumber>)> {
        let mut windows: Vec<_> = self
            .view
            .views
            .iter()
            .filter(|(window, _)| self.is_ordinary_main_window(**window))
            .filter_map(|(window, view)| {
                let number = view.as_main()?.state.window_switch.number;
                Some((self.engines.attached_window(*window)?, number))
            })
            .collect();
        windows.sort_by_key(|(window, _)| window.engine);
        windows
    }

    /// 창마다 전환 목록을 맞춘다. 키를 받은 창은 이 목록으로 대상과 소비 여부를 바로 정한다.
    pub(crate) fn refresh_main_window_switch(&mut self) {
        let windows = self.ordinary_main_windows();
        let reserved: Vec<_> = self
            .engines()
            .parked_sessions()
            .filter_map(|(state, _)| state.window_switch.number)
            .collect();
        for (id, view) in &mut self.view.views {
            let Some(main) = view.as_main_mut() else {
                continue;
            };
            let roster = self
                .engines
                .attached_window(*id)
                .and_then(|own| Roster::new(windows.clone(), own, reserved.clone()));
            if main.state.window_switch.roster != roster {
                main.state.window_switch.roster = roster;
                main.state.modifier_hint.keys = main.state.window_keys();
                // WebView의 단축키 정책은 그릴 때 이 창의 참가 여부로 다시 만든다.
                main.mark_dirty();
            }
        }
    }

    /// 보관했다가 다시 여는 창의 번호. 보관된 동안 다른 창에 지정하지 못하게 막지만, 그래도 겹치면 다시 여는 창을
    /// 미지정으로 둔다.
    pub(crate) fn restored_window_number(
        &self,
        number: Option<WindowNumber>,
    ) -> Option<WindowNumber> {
        let others = self.ordinary_main_windows().into_iter().map(|(_, n)| n);
        if assignable(number, others) {
            return number;
        }
        tracing::warn!("window number {number:?} is already used; the restored window has none");
        None
    }

    /// 사용자가 전환 키로 고른 창에 포커스를 요청한다. 내부 포커스는 OS가 `Focused`를 보낼 때만 옮긴다.
    /// 요청이 실패하거나 그 사이 창이 닫혔으면 포커스는 그대로다.
    pub(crate) fn focus_main_window(&mut self, target: WindowAttachment) {
        if !self.can_focus_main_window(target) {
            return;
        }
        let Some(view) = self.view.views.get(&target.window) else {
            return;
        };
        let winit = view.base().winit.clone();
        // 트레이로 숨긴 창도 다시 보인다. X11은 보이는지 알려 주지 않아 그때도 부르며, 보이는 창에는 효과가 없다.
        if winit.is_visible() != Some(true) {
            winit.set_visible(true);
        }
        if winit.is_minimized() == Some(true) {
            self.minimize_group(target.window, false);
        }
        winit.focus_window();
    }

    /// 모달이 없고, 키를 받을 때와 같은 창이 아직 일반 메인 윈도우인가.
    pub(crate) fn can_focus_main_window(&self, target: WindowAttachment) -> bool {
        !self.view.is_modal_active()
            && self.engines.attached_window(target.window) == Some(target)
            && self.is_ordinary_main_window(target.window)
    }

    /// 사용자가 메뉴에서 고른 번호를 지정하거나 해제한다. 다른 메인 윈도우(보관된 것 포함)가 쓰는 번호면 아무 값도
    /// 바꾸지 않고 요청한 창에 알린다.
    pub(crate) fn set_window_switch_number(
        &mut self,
        target: WindowAttachment,
        number: Option<WindowNumber>,
    ) {
        if self.engines.attached_window(target.window) != Some(target)
            || !self.is_ordinary_main_window(target.window)
        {
            return;
        }
        let others: Vec<_> = self
            .ordinary_main_windows()
            .into_iter()
            .filter(|(window, _)| *window != target)
            .map(|(_, number)| number)
            .chain(
                self.engines()
                    .parked_sessions()
                    .map(|(state, _)| state.window_switch.number),
            )
            .collect();
        let accepted = assignable(number, others);
        let Some(main) = self
            .view
            .views
            .get_mut(&target.window)
            .and_then(|view| view.as_main_mut())
        else {
            return;
        };
        if accepted {
            main.state.window_switch.number = number;
        } else if let Some(number) = number {
            main.state.toasts.push(
                crate::i18n::t_fmt("window_number.taken", &number.get().to_string()),
                crate::adapters::ui::ToastKind::Warning,
                crate::adapters::ui::ToastScope::Window,
            );
        }
        main.mark_dirty();
        self.refresh_main_window_switch();
    }
}

// X11 이벤트 루프로 App 을 만드는 시험이라 Linux 에서만 컴파일한다(window_access_role_tests 와 같다).
#[cfg(all(test, target_os = "linux", feature = "gui"))]
#[path = "tests/main_window_switch_tests.rs"]
mod tests;
